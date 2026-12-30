use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

use crate::ast::{Expr, Node, Pattern, Plan, TypeExpr};
use crate::value::{json_quote, parse_json, Op, Proto, Value, SMALL_LIST_CAP};


// ---------------------------------------------------------------------------
// Process-wide worker pool for parallel layers / `gather`
// ---------------------------------------------------------------------------
pub mod par {
    use std::cell::Cell;
    use std::collections::VecDeque;
    use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};

    type Job = Box<dyn FnOnce() + Send + 'static>;

    /// Upper bound on pooled threads. A single parallel batch wider than this (or any batch
    /// submitted from inside a pool worker) runs on fresh scoped threads instead.
    const MAX_WORKERS: usize = 64;

    struct PoolState {
        q: VecDeque<Job>,
        workers: usize,
    }

    struct Pool {
        st: Mutex<PoolState>,
        cv: Condvar,
    }

    static POOL: OnceLock<Arc<Pool>> = OnceLock::new();

    thread_local! {
        static IN_WORKER: Cell<bool> = const { Cell::new(false) };
    }

    fn spawn_worker(p: &Arc<Pool>, idx: usize) {
        let p2 = Arc::clone(p);
        let _ = std::thread::Builder::new().name(format!("ail-worker-{idx}")).spawn(move || {
            IN_WORKER.with(|c| c.set(true));
            loop {
                let job = {
                    let mut st = p2.st.lock().unwrap_or_else(|e| e.into_inner());
                    loop {
                        if let Some(j) = st.q.pop_front() { break j; }
                        st = p2.cv.wait(st).unwrap_or_else(|e| e.into_inner());
                    }
                };
                job();
            }
        });
    }

    fn pool() -> &'static Arc<Pool> {
        POOL.get_or_init(|| {
            let p = Arc::new(Pool { st: Mutex::new(PoolState { q: VecDeque::new(), workers: 0 }), cv: Condvar::new() });
            let base = std::thread::available_parallelism().map(|v| v.get()).unwrap_or(4).clamp(1, MAX_WORKERS);
            {
                let mut st = p.st.lock().unwrap_or_else(|e| e.into_inner());
                st.workers = base;
            }
            for i in 0..base { spawn_worker(&p, i); }
            p
        })
    }

    /// Run every closure concurrently, reusing the process-wide worker pool; results keep the
    /// input order and a panicking job becomes `None`. The pool grows so that every submitted
    /// job can start immediately — a layer's independent nodes may block waiting on each other
    /// (server + client pairs), so the worker count must never cap the layer's concurrency.
    /// Calls made from inside a pool worker (for example a node body calling `gather(...)`) and
    /// batches wider than `MAX_WORKERS` use fresh scoped threads, so nested parallelism can
    /// never deadlock the pool.
    pub fn run<T: Send + 'static>(jobs: Vec<Box<dyn FnOnce() -> T + Send + 'static>>) -> Vec<Option<T>> {
        let n = jobs.len();
        if n == 0 { return Vec::new(); }
        if n == 1 || n > MAX_WORKERS || IN_WORKER.with(|c| c.get()) {
            return std::thread::scope(|s| {
                let hs: Vec<_> = jobs.into_iter()
                    .map(|j| s.spawn(move || std::panic::catch_unwind(std::panic::AssertUnwindSafe(j)).ok()))
                    .collect();
                hs.into_iter().map(|h| h.join().ok().flatten()).collect()
            });
        }
        let p = pool();
        let mut rxs = Vec::with_capacity(n);
        let mut spawn_list: Vec<usize> = Vec::new();
        for j in jobs {
            let (tx, rx) = mpsc::sync_channel::<T>(1);
            let job: Job = Box::new(move || {
                if let Ok(v) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(j)) {
                    let _ = tx.send(v);
                }
            });
            {
                let mut st = p.st.lock().unwrap_or_else(|e| e.into_inner());
                st.q.push_back(job);
                // make sure enough workers exist to pick every queued job up concurrently
                let want = st.q.len().min(MAX_WORKERS);
                while st.workers < want {
                    let idx = st.workers;
                    st.workers += 1;
                    spawn_list.push(idx);
                }
                p.cv.notify_all();
            }
            rxs.push(rx);
        }
        for idx in spawn_list { spawn_worker(p, idx); }
        rxs.into_iter().map(|rx| rx.recv().ok()).collect()
    }
}

#[derive(Debug, Clone)]
pub struct AilError {
    pub code: &'static str,
    pub msg: String,
    pub node: Option<String>,
    pub line: Option<usize>,
    pub deps: Vec<String>,
    /// Lambda call frames, innermost first (`name @ node`), filled while an error unwinds.
    pub stack: Vec<String>,
    /// Optional user-defined structured data (already JSON-serialized) from `fail`.
    pub data: Option<String>,
    /// Optional repair hint appended to the JSON error (only when present, preserving
    /// the legacy error JSON shape for all existing errors).
    pub hint: Option<String>,
}

impl AilError {
    pub fn new(code: &'static str, msg: impl Into<String>) -> Self {
        AilError { code, msg: msg.into(), node: None, line: None, deps: Vec::new(), stack: Vec::new(), data: None, hint: None }
    }
    pub fn push_frame(&mut self, frame: String) {
        if self.stack.len() < 64 { self.stack.push(frame); }
    }
    pub fn with_node(mut self, n: &str) -> Self {
        if self.node.is_none() { self.node = Some(n.to_string()); }
        self
    }
    pub fn with_line(mut self, line: usize) -> Self {
        if self.line.is_none() { self.line = Some(line); }
        self
    }
    pub fn with_deps(mut self, deps: Vec<String>) -> Self {
        if self.deps.is_empty() { self.deps = deps; }
        self
    }
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        if self.hint.is_none() { self.hint = Some(hint.into()); }
        self
    }
    pub fn exit_code(&self) -> i32 {
        crate::errors::exit_code(self.code)
    }
    pub fn to_json(&self) -> String {
        let node = match &self.node {
            Some(n) => json_quote(n),
            None => "null".into(),
        };
        let line = match self.line { Some(l) => l.to_string(), None => "null".into() };
        let deps: Vec<String> = self.deps.iter().map(|d| json_quote(d)).collect();
        let stack: Vec<String> = self.stack.iter().map(|s| json_quote(s)).collect();
        let data = match &self.data { Some(d) => d.clone(), None => "null".into() };
        let hint_part = match &self.hint {
            Some(h) => format!(",\"hint\":{}", json_quote(h)),
            None => String::new(),
        };
        format!("{{\"code\":{},\"node\":{},\"line\":{},\"deps\":[{}],\"msg\":{},\"stack\":[{}],\"data\":{}{}}}", json_quote(self.code), node, line, deps.join(","), json_quote(&self.msg), stack.join(","), data, hint_part)
    }
}

thread_local! {
    static CALL_DEPTH: std::cell::Cell<usize> = std::cell::Cell::new(0);
}
/// Maximum nested calls (interpreter + AOT). Deep recursion used to abort the process with a stack
/// overflow; beyond this depth it is a catchable `E_DEPTH` error. Use `loop_while` for long iterations.
pub const MAX_CALL_DEPTH: usize = 1000;

pub struct DepthGuard;
impl DepthGuard {
    #[inline]
    pub fn enter(node: &str) -> Result<DepthGuard, AilError> {
        CALL_DEPTH.with(|d| {
            let n = d.get() + 1;
            if n > MAX_CALL_DEPTH {
                Err(err("E_DEPTH", format!("call depth limit {MAX_CALL_DEPTH} exceeded — use loop_while for long iterations instead of deep recursion"), node))
            } else { d.set(n); Ok(DepthGuard) }
        })
    }
}
impl Drop for DepthGuard {
    fn drop(&mut self) { CALL_DEPTH.with(|d| d.set(d.get().saturating_sub(1))); }
}

thread_local! {
    static NATIVE_CALL_NODE: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None);
}
struct NativeNodeGuard(bool);
impl Drop for NativeNodeGuard {
    fn drop(&mut self) {
        if self.0 { NATIVE_CALL_NODE.with(|c| *c.borrow_mut() = None); }
    }
}
fn native_call(nf: &crate::value::NativeFn, args: &[Value], node: &str) -> Result<Value, AilError> {
    let _g = DepthGuard::enter(node)?;
    let outer = NATIVE_CALL_NODE.with(|c| {
        let mut b = c.borrow_mut();
        if b.is_none() { *b = Some(node.to_string()); true } else { false }
    });
    let _ng = NativeNodeGuard(outer);
    match nf.call(args) {
        Ok(v) => Ok(v),
        Err(mut e) => {
            if let Some(fname) = nf.frame_name() {
                let fnode = NATIVE_CALL_NODE.with(|c| c.borrow().clone()).unwrap_or_else(|| node.to_string());
                e.push_frame(format!("{fname} @ {fnode}"));
            }
            Err(e)
        }
    }
}

pub const BUILTINS: &[&str] = &[
    "len", "str", "int", "type", "read_file", "write_file", "file_exists", "glob", "lines",
    "split", "join", "json", "parse_json", "map", "filter", "fold", "range", "get", "keys",
    "has", "put", "merge", "entries", "values", "get_or", "update", "stop", "continue", "fold_while", "verify", "verify_eq", "validate", "gather", "transaction", "attempt", "print", "join_path", "sh", "exec", "sleep_ms", "trim", "contains", "all", "any",
    "loop_while", "sum", "min", "max", "sort", "sort_by", "find", "find_index", "flat_map", "zip", "uniq", "slice", "replace", "count", "rev", "count_lines", "mkdir", "parent", "read_json", "write_json", "env", "cwd", "http_get", "http_post",
    "startswith", "endswith", "upper", "lower", "now",
    "abs", "sqrt", "pow", "floor", "ceil", "round", "ln", "log_base", "log2", "log10", "exp", "sin", "cos", "tan", "asin", "acos", "atan", "atan2", "hypot", "is_nan", "is_inf", "random_float", "pi", "e", "basename", "extension",
    // stdlib (src/stdlib.rs)
    "args", "cli", "arg", "read_stdin", "read_line", "eprint", "debug", "log", "fail", "exit", "sandbox_set", "sandbox_get",
    "ffi_open", "ffi_call", "ffi_close", "ffi_struct", "ffi_alloc", "ffi_free", "ffi_get", "ffi_set", "ffi_callback", "ffi_callback_free", "ffi_callback_error",
    "ffi_parse_header", "ffi_load_header", "ffi_define_structs", "daemonize",
    "buf_new", "buf_from_bytes", "buf_to_bytes", "buf_len", "buf_get", "buf_set", "buf_push", "buf_fill", "buf_slice", "buf_copy",
    "task", "await", "cancel", "cancelled", "channel", "send", "recv", "try_recv", "close", "cell", "cell_get", "cell_set", "cell_update",
    "vec_new", "vec_from", "vec_push", "vec_get", "vec_set", "vec_len", "vec_pop", "vec_to_list", "vec_slice", "vec_extend", "vec_clear",
    "dict_new", "dict_from", "dict_set", "dict_get", "dict_has", "dict_del", "dict_len", "dict_keys", "dict_to_map", "dict_extend", "dict_clear",
    "net_resolve", "net_tcp_connect", "net_tcp_listen", "net_accept", "net_read", "net_read_exact", "net_read_all", "net_write", "net_close", "net_peer", "net_local", "net_set_nonblocking", "net_connected", "poll_new", "poll_add", "poll_mod", "poll_del", "poll_wait", "poll_close", "pid", "pid_alive", "signal_subscribe", "signal_next", "signal_send", "watch_dir", "watch_next", "watch_close",
    "net_udp_bind", "net_udp_send", "net_udp_recv", "net_unix_connect", "net_unix_listen", "net_tls_connect", "net_tls_accept",
    "append_file", "list_dir", "remove_file", "remove_dir_all", "rename", "copy_file", "copy_tree", "temp_dir", "file_size",
    "bytes_from_text", "bytes_to_text", "bytes_to_text_lossy", "bytes_from_ints", "bytes_to_ints", "bytes_from_f64", "bytes_to_f64", "bytes_from_f32", "bytes_to_f32",
    "bytes_slice", "bytes_concat", "read_bytes", "write_bytes", "append_bytes", "read_stdin_bytes",
    "crc32", "x25519", "ed25519_public", "ed25519_sign", "ed25519_verify", "poly1305", "rsa_verify_sha256", "ecdsa_p256_verify", "ecdsa_p521_verify",
    "b64_decode_bytes", "hex_decode_bytes", "zlib_compress_bytes", "zlib_decompress_bytes",
    "sha512", "random_bytes", "random_int", "uuid", "pbkdf2_hmac", "ct_equal", "aes_gcm_encrypt", "aes_gcm_decrypt", "aes_cbc_encrypt", "aes_cbc_decrypt",
    "chacha20_xor", "chacha20_poly1305_encrypt", "chacha20_poly1305_decrypt",
    "gzip_compress", "gzip_decompress", "gzip_compress_bytes", "gzip_decompress_bytes",
    "zip_list", "zip_read", "zip_extract", "zip_create", "tar_list", "tar_read", "tar_extract", "tar_create",
    "file_stat", "read_bytes_range", "write_bytes_at", "read_lines", "exec_stream", "sh_stream", "http_download", "multipart_encode", "multipart_parse",
    "b64_encode", "b64_decode", "hex_encode", "hex_decode", "sha256", "sha512", "md5", "sha1", "hmac_sha256", "hmac_sha512",
    "zlib_compress", "zlib_decompress", "html_escape", "html_unescape", "html_text", "html_links",
    "html_parse", "xml_parse", "html_select", "xml_find", "node_text", "node_attr", "html_serialize", "xml_serialize", "http_request",
    "url_encode", "url_decode", "url_build_query", "parse_query", "parse_url",
    "now_ms", "date_parse", "date_format", "date_parts", "date_from_parts", "date_add", "date_diff", "tz_offset",
    "csv_parse", "csv_records", "csv_write", "toml_parse", "toml_write", "yaml_parse", "yaml_write", "yaml_parse_all", "yaml_write_all", "ini_parse", "ini_write",
    "re_test", "re_find", "re_find_all", "re_match", "re_replace", "re_split",
    "sqlite_query", "sqlite_exec", "sqlite_batch", "seq", "http_serve", "ws_exchange", "ws_serve",
    "shared_state_get", "shared_state_set", "shared_state_delete", "shared_state_update", "shared_state_incr", "shared_state_list", "shared_state_tx", "shared_state_wait",
    "checksum16", "ipv4_packet_build", "ipv4_packet_parse", "udp_packet_build", "udp_packet_parse", "icmp_echo_build", "icmp_packet_parse",
    "raw_socket_open", "raw_send_to", "raw_recv_from", "raw_close", "systemd_unit",
];

pub fn is_builtin(name: &str) -> bool {
    BUILTINS.contains(&name)
}

/// Static arity table for builtins: `(min_args, max_args)`, `usize::MAX` = variadic.
/// Derived from the runtime `need`/`need_args` checks so the static check never rejects a
/// call the runtime would accept. Used by `static_check` to turn wrong-arity builtin calls
/// into compile-time `E_STATIC` errors instead of runtime `E_ARITY`/`E_ARGS`.
/// Argument kind constraints for builtins whose runtime check is strictly one kind
/// (wrong literal/known-kind argument would be a runtime `E_TYPE`). `None` = unchecked.
pub fn builtin_arg_accepts(name: &str, idx: usize) -> Option<&'static [&'static str]> {
    match (name, idx) {
        ("upper" | "lower" | "trim" | "parse_json" | "read_file" | "write_file", 0) => Some(&["string"]),
        ("split" | "contains", 0) | ("split" | "contains", 1) => Some(&["string"]),
        ("replace", 0) | ("replace", 1) | ("replace", 2) => Some(&["string"]),
        ("join", 0) => Some(&["string"]),
        ("join", 1) => Some(&["list"]),
        ("int", 0) => Some(&["string", "number"]),
        ("map" | "filter" | "all" | "any" | "fold" | "fold_while" | "sort" | "sum" | "min" | "max", 0) => Some(&["list"]),
        ("values", 0) => Some(&["map", "list"]),
        ("keys" | "entries" | "put" | "get_or" | "update", 0) => Some(&["map"]),
        ("merge", _) => Some(&["map"]),
        ("range", 0) | ("range", 1) => Some(&["number"]),
        ("abs" | "floor" | "ceil" | "round" | "sqrt", 0) => Some(&["number"]),
        ("ln" | "log2" | "log10" | "exp" | "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "is_nan" | "is_inf", 0) => Some(&["number"]),
        ("pow" | "log_base" | "atan2" | "hypot", 0) | ("pow" | "log_base" | "atan2" | "hypot", 1) => Some(&["number"]),
        ("len", 0) => Some(&["string", "list", "map", "bytes"]),
        ("startswith" | "endswith", 0) | ("startswith" | "endswith", 1) => Some(&["string"]),
        ("zip", 0) | ("zip", 1) => Some(&["list"]),
        ("flat_map" | "uniq" | "rev" | "sort_by" | "count", 0) => Some(&["list"]),
        ("slice", 0) => Some(&["list", "string"]),
        ("slice", 1) | ("slice", 2) => Some(&["number"]),
        ("shared_state_get" | "shared_state_set" | "shared_state_delete" | "shared_state_update" | "shared_state_incr" | "shared_state_list" | "shared_state_tx" | "shared_state_wait", 0) => Some(&["string"]),
        ("shared_state_get" | "shared_state_set" | "shared_state_delete" | "shared_state_update" | "shared_state_incr" | "shared_state_wait", 1) => Some(&["string"]),
        ("shared_state_incr", 2) | ("shared_state_wait", 3) => Some(&["number"]),
        ("shared_state_list", 1) => Some(&["string"]),
        _ => None,
    }
}

pub fn builtin_arity(name: &str) -> Option<(usize, usize)> {
    Some(match name {
        "len" => (1, 1),
        "str" => (1, 1),
        "int" => (1, 1),
        "type" => (1, 1),
        "read_file" => (1, 1),
        "write_file" => (2, 2),
        "file_exists" => (1, 1),
        "glob" => (1, 2),
        "lines" => (1, 1),
        "split" => (2, 2),
        "join" => (2, 2),
        "json" => (1, 1),
        "parse_json" => (1, 1),
        "map" => (2, 2),
        "filter" => (2, 2),
        "fold" => (3, 3),
        "range" => (1, 2),
        "get" => (2, 2),
        "keys" => (1, 1),
        "has" => (2, 2),
        "put" => (3, 3),
        "merge" => (2, usize::MAX),
        "entries" => (1, 1),
        "values" => (1, 1),
        "get_or" => (3, 3),
        "update" => (4, 4),
        "stop" => (1, 1),
        "continue" => (1, 1),
        "fold_while" => (3, 4),
        "verify" => (2, 2),
        "verify_eq" => (2, 3),
        "validate" => (2, 2),
        "gather" => (1, 2),
        "transaction" => (2, 2),
        "attempt" => (2, 2),
        "print" => (0, usize::MAX),
        "join_path" => (2, 2),
        "sh" => (1, 1),
        "exec" => (1, 2),
        "sleep_ms" => (1, 1),
        "trim" => (1, 1),
        "contains" => (2, 2),
        "all" => (2, 2),
        "any" => (2, 2),
        "loop_while" => (3, 3),
        "sum" => (1, 1),
        "min" => (1, 1),
        "max" => (1, 1),
        "sort" => (1, 1),
        "sort_by" => (2, 2),
        "find" => (2, 2),
        "find_index" => (2, 2),
        "flat_map" => (2, 2),
        "zip" => (2, 2),
        "uniq" => (1, 1),
        "slice" => (3, 3),
        "replace" => (3, 3),
        "count" => (2, 2),
        "rev" => (1, 1),
        "count_lines" => (1, 1),
        "mkdir" => (1, 1),
        "parent" => (1, 1),
        "read_json" => (1, 1),
        "write_json" => (2, 2),
        "env" => (1, 2),
        "cwd" => (0, 0),
        "http_get" => (1, 2),
        "http_post" => (2, 3),
        "startswith" => (2, 2),
        "endswith" => (2, 2),
        "upper" => (1, 1),
        "lower" => (1, 1),
        "now" => (0, 0),
        "abs" => (1, 1),
        "sqrt" => (1, 1),
        "pow" => (2, 2),
        "floor" => (1, 1),
        "ceil" => (1, 1),
        "round" => (1, 2),
        "ln" => (1, 1),
        "log_base" => (2, 2),
        "log2" => (1, 1),
        "log10" => (1, 1),
        "exp" => (1, 1),
        "sin" => (1, 1),
        "cos" => (1, 1),
        "tan" => (1, 1),
        "asin" => (1, 1),
        "acos" => (1, 1),
        "atan" => (1, 1),
        "atan2" => (2, 2),
        "hypot" => (2, 2),
        "is_nan" => (1, 1),
        "is_inf" => (1, 1),
        "random_float" => (0, 0),
        "pi" => (0, 0),
        "e" => (0, 0),
        "basename" => (1, 1),
        "extension" => (1, 1),
        "args" => (0, 0),
        "sandbox_set" => (1, 1),
        "sandbox_get" => (0, 0),
        "cli" => (0, 1),
        "arg" => (1, 2),
        "read_stdin" => (0, 0),
        "read_line" => (0, 1),
        "eprint" => (1, 1),
        "debug" => (1, 2),
        "log" => (2, 3),
        "fail" => (1, 3),
        "exit" => (1, 1),
        "ffi_open" => (0, 1),
        "ffi_call" => (3, 4),
        "ffi_close" => (1, 1),
        "ffi_struct" => (2, 3),
        "ffi_alloc" => (1, 2),
        "ffi_free" => (1, 1),
        "ffi_get" => (2, 2),
        "ffi_set" => (3, 3),
        "ffi_callback" => (2, 2),
        "ffi_callback_free" => (1, 1),
        "ffi_callback_error" => (1, 1),
        "ffi_parse_header" => (1, 1),
        "ffi_load_header" => (1, 1),
        "ffi_define_structs" => (1, 2),
        "daemonize" => (0, 1),
        "buf_new" => (1, 2),
        "buf_from_bytes" => (1, 1),
        "buf_to_bytes" => (1, 1),
        "buf_len" => (1, 1),
        "buf_get" => (2, 2),
        "buf_set" => (3, 3),
        "buf_push" => (2, 2),
        "buf_fill" => (2, 2),
        "buf_slice" => (2, 3),
        "buf_copy" => (5, 5),
        "task" => (1, 1),
        "await" => (1, 1),
        "cancel" => (1, 1),
        "cancelled" => (0, 0),
        "channel" => (0, 1),
        "send" => (2, 2),
        "recv" => (1, 2),
        "try_recv" => (1, 1),
        "close" => (1, 1),
        "cell" => (1, 1),
        "cell_get" => (1, 1),
        "cell_set" => (2, 2),
        "cell_update" => (2, 2),
        "vec_new" => (0, 0),
        "vec_from" => (1, 1),
        "vec_push" => (2, 2),
        "vec_get" => (2, 2),
        "vec_set" => (3, 3),
        "vec_len" => (1, 1),
        "vec_pop" => (1, 1),
        "vec_to_list" => (1, 1),
        "vec_slice" => (3, 3),
        "vec_extend" => (2, 2),
        "vec_clear" => (1, 1),
        "dict_new" => (0, 0),
        "dict_from" => (1, 1),
        "dict_set" => (3, 3),
        "dict_get" => (2, 2),
        "dict_has" => (2, 2),
        "dict_del" => (2, 2),
        "dict_len" => (1, 1),
        "dict_keys" => (1, 1),
        "dict_to_map" => (1, 1),
        "dict_extend" => (2, 2),
        "dict_clear" => (1, 1),
        "net_resolve" => (1, 2),
        "net_tcp_connect" => (2, 3),
        "net_tcp_listen" => (2, 3),
        "net_set_nonblocking" => (1, 2),
        "net_connected" => (1, 1),
        "poll_new" => (0, 0),
        "poll_add" => (2, 3),
        "poll_mod" => (3, 3),
        "poll_del" => (2, 2),
        "poll_wait" => (1, 2),
        "poll_close" => (1, 1),
        "pid" => (0, 0),
        "pid_alive" => (1, 1),
        "signal_subscribe" => (1, 1),
        "signal_next" => (1, 2),
        "signal_send" => (1, 2),
        "watch_dir" => (1, 2),
        "watch_next" => (1, 2),
        "watch_close" => (1, 1),
        "net_accept" => (1, 2),
        "net_read" => (2, 3),
        "net_read_exact" => (2, 3),
        "net_read_all" => (1, 2),
        "net_write" => (2, 3),
        "net_close" => (1, 1),
        "net_peer" => (1, 1),
        "net_local" => (1, 1),
        "net_udp_bind" => (2, 2),
        "net_udp_send" => (4, 4),
        "net_udp_recv" => (1, 2),
        "net_unix_connect" => (1, 2),
        "net_unix_listen" => (1, 2),
        "net_tls_connect" => (2, 3),
        "net_tls_accept" => (3, 4),
        "append_file" => (2, 2),
        "list_dir" => (1, 1),
        "remove_file" => (1, 1),
        "remove_dir_all" => (1, 1),
        "rename" => (2, 2),
        "copy_file" => (2, 2),
        "copy_tree" => (2, 2),
        "temp_dir" => (0, 0),
        "file_size" => (1, 1),
        "bytes_from_text" => (1, 1),
        "bytes_to_text" => (1, 1),
        "bytes_to_text_lossy" => (1, 1),
        "bytes_from_ints" => (1, 1),
        "bytes_to_ints" => (1, 1),
        "bytes_from_f64" => (1, 1),
        "bytes_to_f64" => (1, 1),
        "bytes_from_f32" => (1, 1),
        "bytes_to_f32" => (1, 1),
        "bytes_slice" => (2, 3),
        "bytes_concat" => (1, 64),
        "read_bytes" => (1, 1),
        "write_bytes" => (2, 2),
        "crc32" => (1, 1),
        "x25519" => (1, 2),
        "ed25519_public" => (1, 1),
        "ed25519_sign" => (2, 2),
        "ed25519_verify" => (3, 3),
        "poly1305" => (2, 2),
        "rsa_verify_sha256" => (4, 4),
        "ecdsa_p256_verify" => (5, 5),
        "ecdsa_p521_verify" => (5, 5),
        "append_bytes" => (2, 2),
        "read_stdin_bytes" => (0, 1),
        "b64_decode_bytes" => (1, 1),
        "hex_decode_bytes" => (1, 1),
        "zlib_compress_bytes" => (1, 1),
        "zlib_decompress_bytes" => (1, 1),
        "sha512" => (1, 1),
        "random_bytes" => (1, 1),
        "random_int" => (2, 2),
        "uuid" => (0, 0),
        "pbkdf2_hmac" => (4, 5),
        "ct_equal" => (2, 2),
        "aes_gcm_encrypt" => (2, 3),
        "aes_gcm_decrypt" => (4, 5),
        "chacha20_xor" => (3, 4),
        "chacha20_poly1305_encrypt" => (2, 3),
        "chacha20_poly1305_decrypt" => (4, 5),
        "aes_cbc_encrypt" => (3, 3),
        "aes_cbc_decrypt" => (3, 3),
        "gzip_compress" => (1, 1),
        "gzip_decompress" => (1, 1),
        "gzip_compress_bytes" => (1, 1),
        "gzip_decompress_bytes" => (1, 1),
        "zip_list" => (1, 1),
        "zip_read" => (2, 3),
        "zip_extract" => (2, 3),
        "zip_create" => (2, 3),
        "tar_list" => (1, 1),
        "tar_read" => (2, 2),
        "tar_extract" => (2, 2),
        "tar_create" => (2, 2),
        "file_stat" => (1, 1),
        "read_bytes_range" => (2, 3),
        "write_bytes_at" => (3, 3),
        "read_lines" => (1, 1),
        "exec_stream" => (1, 3),
        "sh_stream" => (1, 2),
        "http_download" => (2, 3),
        "multipart_encode" => (1, 2),
        "multipart_parse" => (2, 2),
        "b64_encode" => (1, 1),
        "b64_decode" => (1, 1),
        "hex_encode" => (1, 1),
        "hex_decode" => (1, 1),
        "sha256" => (1, 1),
        "md5" => (1, 1),
        "sha1" => (1, 1),
        "hmac_sha256" => (2, 2),
        "hmac_sha512" => (2, 2),
        "zlib_compress" => (1, 1),
        "zlib_decompress" => (1, 1),
        "html_escape" => (1, 1),
        "html_unescape" => (1, 1),
        "html_text" => (1, 1),
        "html_links" => (1, 1),
        "html_parse" => (1, 1),
        "xml_parse" => (1, 1),
        "html_select" => (2, 2),
        "xml_find" => (2, 2),
        "node_text" => (1, 1),
        "node_attr" => (2, 2),
        "html_serialize" => (1, 1),
        "xml_serialize" => (1, 1),
        "http_request" => (1, 2),
        "url_encode" => (1, 1),
        "url_decode" => (1, 1),
        "url_build_query" => (1, 1),
        "parse_query" => (1, 1),
        "parse_url" => (1, 1),
        "now_ms" => (0, 0),
        "date_parse" => (1, 1),
        "date_format" => (1, 3),
        "date_parts" => (1, 2),
        "date_from_parts" => (1, 1),
        "date_add" => (3, 3),
        "date_diff" => (2, 3),
        "tz_offset" => (2, 2),
        "csv_parse" => (1, 2),
        "csv_records" => (1, 2),
        "csv_write" => (1, 2),
        "toml_parse" => (1, 1),
        "toml_write" => (1, 1),
        "yaml_parse" => (1, 1),
        "yaml_write" => (1, 1),
        "yaml_parse_all" => (1, 1),
        "yaml_write_all" => (1, 1),
        "ini_parse" => (1, 1),
        "ini_write" => (1, 1),
        "re_test" => (2, 2),
        "re_find" => (2, 2),
        "re_find_all" => (2, 2),
        "re_match" => (2, 2),
        "re_replace" => (3, 3),
        "re_split" => (2, 2),
        "sqlite_query" => (2, 3),
        "sqlite_exec" => (2, 3),
        "sqlite_batch" => (2, 3),
        "shared_state_get" => (2, 2),
        "shared_state_set" => (3, 3),
        "shared_state_delete" => (2, 2),
        "shared_state_update" => (4, 4),
        "shared_state_incr" => (2, 3),
        "shared_state_list" => (1, 2),
        "shared_state_tx" => (2, 2),
        "shared_state_wait" => (4, 4),
        "checksum16" => (1, 1),
        "ipv4_packet_build" => (1, 1),
        "ipv4_packet_parse" => (1, 1),
        "udp_packet_build" => (1, 1),
        "udp_packet_parse" => (1, 1),
        "icmp_echo_build" => (1, 1),
        "icmp_packet_parse" => (1, 1),
        "raw_socket_open" => (0, 1),
        "raw_send_to" => (3, 4),
        "raw_recv_from" => (1, 3),
        "raw_close" => (1, 1),
        "systemd_unit" => (1, 1),
        "seq" => (1, 1),
        "http_serve" => (2, 3),
        "ws_exchange" => (2, 3),
        "ws_serve" => (2, 3),
        _ => return None,
    })
}


// ---------- static analysis ----------
/// References of a node used for scheduling: a lambda node may reference itself (recursion).
pub fn node_dep_refs(n: &Node) -> BTreeSet<String> {
    let mut refs = BTreeSet::new();
    collect_refs(&n.expr, &mut Vec::new(), &mut refs);
    if matches!(n.expr, Expr::Lambda { .. }) || expr_has_hole(&n.expr) {
        refs.remove(&n.name);
    }
    refs
}

pub fn expr_has_hole(expr: &Expr) -> bool {
    match expr {
        Expr::Hole { .. } => true,
        Expr::List(xs) => xs.iter().any(expr_has_hole),
        Expr::Map(ps) => ps.iter().any(|(_, v)| expr_has_hole(v)),
        Expr::Call(f, args) => expr_has_hole(f) || args.iter().any(expr_has_hole),
        Expr::Index(a, b) | Expr::Binary(_, a, b) => expr_has_hole(a) || expr_has_hole(b),
        Expr::Unary(_, e) => expr_has_hole(e),
        Expr::Lambda { body, .. } => expr_has_hole(body),
        Expr::When { subject, arms } => expr_has_hole(subject) || arms.iter().any(|a| a.guard.as_ref().map(expr_has_hole).unwrap_or(false) || expr_has_hole(&a.body)),
        Expr::Let(_, v, b) => expr_has_hole(v) || expr_has_hole(b),
        _ => false,
    }
}

pub fn collect_refs(expr: &Expr, bound: &mut Vec<String>, out: &mut BTreeSet<String>) {
    match expr {
        Expr::Ident(n) => {
            if !bound.contains(n) { out.insert(n.clone()); }
        }
        Expr::List(xs) => for x in xs.iter() { collect_refs(x, bound, out); },
        Expr::Map(ps) => for (_, v) in ps { collect_refs(v, bound, out); },
        Expr::Call(f, args) => { collect_refs(f, bound, out); for a in args { collect_refs(a, bound, out); } }
        Expr::Index(a, b) => { collect_refs(a, bound, out); collect_refs(b, bound, out); }
        Expr::Unary(_, e) => collect_refs(e, bound, out),
        Expr::Binary(_, a, b) => { collect_refs(a, bound, out); collect_refs(b, bound, out); }
        Expr::Lambda { params, body, .. } => {
            let added: Vec<String> = params.iter().filter(|p| !bound.contains(p)).cloned().collect();
            for p in &added { bound.push(p.clone()); }
            collect_refs(body, bound, out);
            for _ in &added { bound.pop(); }
        }
        Expr::Let(name, val, body) => {
            collect_refs(val, bound, out);
            bound.push(name.clone());
            collect_refs(body, bound, out);
            bound.pop();
        }
        Expr::When { subject, arms } => {
            collect_refs(subject, bound, out);
            for arm in arms {
                let before = bound.len();
                pattern_binds(&arm.pattern, bound);
                if let Some(g) = &arm.guard { collect_refs(g, bound, out); }
                collect_refs(&arm.body, bound, out);
                bound.truncate(before);
            }
        }
        Expr::Hole { must: Some(m), .. } => collect_refs(m, bound, out),
        Expr::Nil | Expr::Bool(_) | Expr::Int(_) | Expr::Num(_) | Expr::Str(_) | Expr::Hole { .. } => {}
    }
}

fn pattern_binds(p: &Pattern, out: &mut Vec<String>) {
    match p {
        Pattern::Bind(n, _) => { if !out.contains(n) { out.push(n.clone()); } }
        Pattern::List(xs) => for x in xs.iter() { pattern_binds(x, out); },
        Pattern::Map(fs) => for (_, x) in fs { pattern_binds(x, out); },
        _ => {}
    }
}

fn try_match(p: &Pattern, v: &Value) -> Option<BTreeMap<String, Value>> {
    let mut binds = BTreeMap::new();
    match p {
        Pattern::Wild => {}
        Pattern::Bind(name, ty) => {
            if let Some(t) = ty { if !t.matches(v) { return None; } }
            binds.insert(name.clone(), v.clone());
        }
        Pattern::Num(n) => { let ok = {
    let __v = v;
    '__m: {
        if let Some(i) = __v.as_int() { break '__m (i as f64) == *n; }
        if let Some(x) = __v.as_num() { break '__m x == *n; }
        break '__m false;
    }
}; if !ok { return None; } }
        Pattern::Str(s) => { if !v.as_str_ref().map(|x| x == s.as_str()).unwrap_or(false) { return None; } }
        Pattern::Bool(b) => { if v.as_bool() != Some(*b) { return None; } }
        Pattern::Nil => { if !v.is_nil() { return None; } }
        Pattern::List(ps) => {
    let __v = v;
    '__m: {
        if let Some(xs) = __v.as_list() { if xs.len() == ps.len() { break '__m ({
                for (p, x) in ps.iter().zip(xs.iter()) {
                    for (k, val) in try_match(p, x)? { binds.insert(k, val); }
                }
            }); } }
        if let Some(xs) = __v.as_ints() { if xs.len() == ps.len() { break '__m ({
                for (p, i) in ps.iter().zip(xs.iter()) {
                    let x = Value::Int(*i);
                    for (k, val) in try_match(p, &x)? { binds.insert(k, val); }
                }
            }); } }
        if let Some(xs) = __v.as_strs() { if xs.len() == ps.len() { break '__m ({
                for (p, s) in ps.iter().zip(xs.iter()) {
                    let x = Value::str(s);
                    for (k, val) in try_match(p, &x)? { binds.insert(k, val); }
                }
            }); } }
        if let Some(xs) = __v.as_floats() { if xs.len() == ps.len() { break '__m ({
                for (p, f) in ps.iter().zip(xs.iter()) {
                    let x = Value::Num(*f);
                    for (k, val) in try_match(p, &x)? { binds.insert(k, val); }
                }
            }); } }
        if let Some(r) = __v.as_recs() { if r.nrows() == ps.len() { break '__m ({
                let n = r.ncols;
                for (i, p) in ps.iter().enumerate() {
                    let x = Value::recs_row_value(&r.keys, &r.flat[i * n..i * n + n]);
                    for (k, val) in try_match(p, &x)? { binds.insert(k, val); }
                }
            }); } }
        if let Some(mx) = __v.as_matrix() { if mx.nrows() == ps.len() { break '__m ({
                for (i, p) in ps.iter().enumerate() {
                    let x = mx.row_value(i);
                    for (k, val) in try_match(p, &x)? { binds.insert(k, val); }
                }
            }); } }
        return None;
    }
},
        Pattern::Map(fs) => {
    let __v = v;
    '__m: {
        if let Some(m) = __v.as_map() { break '__m ({
                for (k, p) in fs {
                    let val = m.get(k)?;
                    for (bk, bv) in try_match(p, val)? { binds.insert(bk, bv); }
                }
            }); }
        return None;
    }
},
    }
    Some(binds)
}

#[allow(dead_code)]
fn _type_check(v: &Value, t: &TypeExpr) -> bool { t.matches(v) }

#[derive(Clone)]
enum LitVal { Num(f64), Str(String), Bool(bool), Nil }

fn pattern_matches_literal(p: &Pattern, lit: &LitVal) -> bool {
    match p {
        Pattern::Wild => true,
        Pattern::Bind(_, None) => true,
        Pattern::Bind(_, Some(t)) => type_can_hold_literal(t, lit),
        Pattern::Num(n) => matches!(lit, LitVal::Num(x) if *x == *n),
        Pattern::Str(s) => matches!(lit, LitVal::Str(x) if x == s),
        Pattern::Bool(b) => matches!(lit, LitVal::Bool(x) if x == b),
        Pattern::Nil => matches!(lit, LitVal::Nil),
        _ => true,
    }
}

fn type_can_hold_literal(t: &TypeExpr, lit: &LitVal) -> bool {
    match t {
        TypeExpr::Any => true,
        TypeExpr::Number => matches!(lit, LitVal::Num(_)),
        TypeExpr::String => matches!(lit, LitVal::Str(_)),
        TypeExpr::Bool => matches!(lit, LitVal::Bool(_)),
        TypeExpr::Nil => matches!(lit, LitVal::Nil),
        TypeExpr::Union(ts) => ts.iter().any(|x| type_can_hold_literal(x, lit)),
        _ => false,
    }
}

fn literal_subject(e: &Expr) -> Option<(LitVal, String)> {
    match e {
        Expr::Int(i) => Some((LitVal::Num(*i as f64), format!("{i}"))),
        Expr::Num(n) => Some((LitVal::Num(*n), format!("{n}"))),
        Expr::Str(s) => Some((LitVal::Str(s.clone()), format!("{s:?}"))),
        Expr::Bool(b) => Some((LitVal::Bool(*b), format!("{b}"))),
        Expr::Nil => Some((LitVal::Nil, "nil".to_string())),
        Expr::Unary(op, x) if op == "-" => match &**x {
            Expr::Int(i) => Some((LitVal::Num(-(*i as f64)), format!("-{i}"))),
            Expr::Num(n) => Some((LitVal::Num(-*n), format!("-{n}"))),
            _ => None,
        },
        _ => None,
    }
}

fn check_when_static(subject: &Expr, arms: &[crate::ast::Arm], node: &str, line: usize, contracts: &BTreeMap<String, Option<TypeExpr>>, errors: &mut Vec<AilError>) {
    // Dead-arm check runs regardless of a catch-all arm: a literal/list/map pattern whose shape
    // cannot match the subject's statically known kind is unreachable even with `_ =>` present.
    if let Some(kind) = infer_kind(subject, contracts) {
        for (i, arm) in arms.iter().enumerate() {
            let compat = match (&arm.pattern, kind) {
                (Pattern::Wild, _) | (Pattern::Bind(_, None), _) => true,
                // typed binds are runtime type tests: a non-matching type falls through to the next arm
                (Pattern::Bind(_, Some(_)), _) => true,
                (Pattern::Bool(_), "bool") => true,
                (Pattern::Num(_), "number") => true,
                (Pattern::Str(_), "string") => true,
                (Pattern::Nil, "nil") => true,
                (Pattern::List(_), "list") => true,
                (Pattern::Map(_), "map") => true,
                _ => false,
            };
            if !compat {
                errors.push(AilError::new("E_STATIC", format!("node `{node}`: when arm {} can never match: subject is {kind}, pattern is incompatible", i + 1)).with_node(node).with_line(line));
                return;
            }
        }
    }
    let catchall = arms.iter().any(|a| matches!(a.pattern, Pattern::Wild) || matches!(&a.pattern, Pattern::Bind(_, None)));
    if catchall { return; }
    if let Some((lit, desc)) = literal_subject(subject) {
        let matched = arms.iter().any(|a| a.guard.is_none() && pattern_matches_literal(&a.pattern, &lit));
        if !matched {
            errors.push(AilError::new("E_STATIC", format!("node `{node}`: when on literal {desc} has no matching arm (would be E_MATCH at runtime)")).with_node(node).with_line(line));
        }
        return;
    }
    match infer_kind(subject, contracts) {
        Some("bool") => {
            let covers_true = arms.iter().any(|a| pattern_matches_literal(&a.pattern, &LitVal::Bool(true)));
            let covers_false = arms.iter().any(|a| pattern_matches_literal(&a.pattern, &LitVal::Bool(false)));
            let mut missing = Vec::new();
            if !covers_true { missing.push("true"); }
            if !covers_false { missing.push("false"); }
            if !missing.is_empty() {
                errors.push(AilError::new("E_STATIC", format!("node `{node}`: when over bool is not exhaustive: missing {} arm (would be E_MATCH at runtime)", missing.join(" and "))).with_node(node).with_line(line));
            }
        }
        Some("nil") => {
            if !arms.iter().any(|a| pattern_matches_literal(&a.pattern, &LitVal::Nil)) {
                errors.push(AilError::new("E_STATIC", format!("node `{node}`: when over nil needs a `nil =>` or catch-all arm (would be E_MATCH at runtime)")).with_node(node).with_line(line));
            }
        }
        _ => {}
    }
}

/// Static check of typed lambda parameters passed to builtins whose callback input kind is known
/// (`map/filter/...` element kind, `fold`/`fold_while` element, `loop_while` state).
fn check_builtin_lambda_arg(name: &str, args: &[Expr], node: &str, line: usize, contracts: &BTreeMap<String, Option<TypeExpr>>, errors: &mut Vec<AilError>) {
    let elem_spec: Option<(usize, usize, usize)> = match name {
        "map" | "filter" | "flat_map" | "any" | "all" | "find" | "find_index" | "sort_by" | "count" => Some((1, 0, 0)),
        "fold" | "fold_while" => Some((2, 0, 1)),
        _ => None,
    };
    if let Some((lidx, srcidx, pidx)) = elem_spec {
        if let (Some(Expr::Lambda { params, ptypes, .. }), Some(src)) = (args.get(lidx), args.get(srcidx)) {
            if let (Some(Some(pt)), Some(pname)) = (ptypes.get(pidx), params.get(pidx)) {
                if let (Some(want), Some(got)) = (simple_kind(pt), infer_elem_kind(src, contracts)) {
                    if want != got {
                        errors.push(AilError::new("E_STATIC", format!("node `{node}`: lambda parameter `{pname}` expects {want}, but `{name}` yields list elements of {got}")).with_node(node).with_line(line));
                    }
                }
            }
        }
    }
    if name == "loop_while" && args.len() == 3 {
        if let Some(init_ty) = infer_type_of(&args[0], contracts) {
            let got = simple_kind(&init_ty);
            for lidx in [1usize, 2usize] {
                if let Expr::Lambda { params, ptypes, .. } = &args[lidx] {
                    if let (Some(Some(pt)), Some(pname)) = (ptypes.first(), params.first()) {
                        if let (Some(want), Some(g)) = (simple_kind(pt), got) {
                            if want != g {
                                errors.push(AilError::new("E_STATIC", format!("node `{node}`: lambda parameter `{pname}` expects {want}, but loop_while state is {g}")).with_node(node).with_line(line));
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Parameter type hints for callback lambdas of builtins, inferred from the other arguments
/// (`map(xs, fn(x) => ...)` gets `x`'s element type from `xs`; `fold` gets the accumulator
/// type from the init value; `loop_while` gets both lambda parameters the state type).
fn builtin_callback_hints(name: &str, args: &[Expr], contracts: &BTreeMap<String, Option<TypeExpr>>) -> Vec<(usize, Vec<Option<TypeExpr>>)> {
    let mut out: Vec<(usize, Vec<Option<TypeExpr>>)> = Vec::new();
    match name {
        "map" | "filter" | "flat_map" | "any" | "all" | "find" | "find_index" | "sort_by" | "count" => {
            if let Some(Expr::Lambda { params, .. }) = args.get(1) {
                let mut hs: Vec<Option<TypeExpr>> = params.iter().map(|_| None).collect();
                if !hs.is_empty() {
                    hs[0] = args.first().and_then(|s| infer_elem_texpr(s, contracts));
                }
                out.push((1, hs));
            }
        }
        "fold" | "fold_while" => {
            if let Some(Expr::Lambda { params, .. }) = args.get(2) {
                let mut hs: Vec<Option<TypeExpr>> = params.iter().map(|_| None).collect();
                if !hs.is_empty() {
                    hs[0] = args.get(1).and_then(|i| infer_type_of(i, contracts));
                }
                if hs.len() > 1 {
                    hs[1] = args.first().and_then(|s| infer_elem_texpr(s, contracts));
                }
                out.push((2, hs));
            }
        }
        "loop_while" => {
            let st = args.first().and_then(|i| infer_type_of(i, contracts));
            for idx in [1usize, 2usize] {
                if let Some(Expr::Lambda { params, .. }) = args.get(idx) {
                    let mut hs: Vec<Option<TypeExpr>> = params.iter().map(|_| None).collect();
                    if !hs.is_empty() { hs[0] = st.clone(); }
                    out.push((idx, hs));
                }
            }
        }
        _ => {}
    }
    out
}

fn arity_hint(name: &str) -> &'static str {
    if name == "gui_dispatch" || name.ends_with("::gui_dispatch") || name.ends_with("::gui_click") {
        "gui_dispatch(app, action, payload) is fixed 3-arity in AIL; use gui_click(app, action) when there is no payload"
    } else {
        ""
    }
}

fn check_lambda_with_hints(params: &[String], ptypes: &[Option<TypeExpr>], body: &Expr, hints: &[Option<TypeExpr>], node: &str, line: usize, fn_arity: &BTreeMap<String, (usize, Vec<Option<TypeExpr>>)>, contracts: &BTreeMap<String, Option<TypeExpr>>, bound: &mut Vec<String>, errors: &mut Vec<AilError>) {
    let mut b2 = bound.clone();
    b2.extend(params.iter().cloned());
    let mut lc = contracts.clone();
    for p in params { lc.remove(p); }
    for (i, p) in params.iter().enumerate() {
        let t = ptypes.get(i).and_then(|x| x.clone()).or_else(|| hints.get(i).and_then(|x| x.clone()));
        if let Some(t) = t { lc.insert(p.clone(), Some(t)); }
    }
    check_expr_static(body, node, line, fn_arity, &lc, &mut b2, errors);
}

fn check_expr_static(e: &Expr, node: &str, line: usize, fn_arity: &BTreeMap<String, (usize, Vec<Option<TypeExpr>>)>, contracts: &BTreeMap<String, Option<TypeExpr>>, bound: &mut Vec<String>, errors: &mut Vec<AilError>) {
    match e {
        Expr::Call(callee, args) => {
            if let Expr::Ident(n) = &**callee {
                if !fn_arity.contains_key(n) || bound.iter().any(|b| b == n) {
                    if let Some(Some(TypeExpr::Fn(params, _))) = contracts.get(n) {
                        if args.len() != params.len() {
                            let mut e = AilError::new("E_STATIC", format!("node `{node}`: call to fn `{n}` expects {} args, got {}", params.len(), args.len())).with_node(node).with_line(line);
                            let h = arity_hint(n);
                            if !h.is_empty() { e = e.with_hint(h); }
                            errors.push(e);
                        } else {
                            for (i, pt) in params.iter().enumerate() {
                                if let (Some(want), Some(got)) = (simple_kind(pt), args.get(i).and_then(|a| infer_kind(a, contracts))) {
                                    if want != got {
                                        errors.push(AilError::new("E_STATIC", format!("node `{node}`: fn `{n}` parameter {} expects {want}, got {got}", i + 1)).with_node(node).with_line(line));
                                    }
                                }
                            }
                        }
                    }
                }
                if !bound.iter().any(|b| b == n) {
                    if let Some((ar, ptys)) = fn_arity.get(n) {
                        if args.len() != *ar {
                            let mut e = AilError::new("E_STATIC", format!("node `{node}`: call to lambda `{n}` expects {ar} args, got {}", args.len())).with_node(node).with_line(line);
                            let h = arity_hint(n);
                            if !h.is_empty() { e = e.with_hint(h); }
                            errors.push(e);
                        }
                        for (i, pt) in ptys.iter().enumerate() {
                            if let (Some(t), Some(a)) = (pt, args.get(i)) {
                                if let (Some(want), Some(got)) = (simple_kind(t), infer_kind(a, contracts)) {
                                    if want != got {
                                        errors.push(AilError::new("E_STATIC", format!("node `{node}`: lambda `{n}` parameter {} expects {want}, got {got}", i + 1)).with_node(node).with_line(line));
                                    }
                                }
                            }
                        }
                    } else if is_builtin(n) {
                        if let Some((lo, hi)) = builtin_arity(n) {
                            let got = args.len();
                            if got < lo || got > hi {
                                let want = if hi == usize::MAX {
                                    format!("at least {lo} arg{}", if lo == 1 { "" } else { "s" })
                                } else if lo == hi {
                                    format!("{lo} arg{}", if lo == 1 { "" } else { "s" })
                                } else {
                                    format!("{lo}-{hi} args")
                                };
                                errors.push(AilError::new("E_STATIC", format!("node `{node}`: builtin `{n}` expects {want}, got {got}")).with_node(node).with_line(line));
                            }
                        }
                        for (i, a) in args.iter().enumerate() {
                            if let Some(allowed) = builtin_arg_accepts(n, i) {
                                if let Expr::Ident(v) = a {
                                    if bound.iter().any(|b| b == v) { continue; }
                                }
                                if let Some(k) = infer_kind(a, contracts) {
                                    if !allowed.contains(&k) {
                                        let want = if allowed.len() == 1 { allowed[0].to_string() } else { allowed.join(" or ") };
                                        errors.push(AilError::new("E_STATIC", format!("node `{node}`: builtin `{n}` argument {} expects {want}, got {k}", i + 1)).with_node(node).with_line(line));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Expr::Index(obj, key) = &**callee {
                if let Expr::Str(field) = &**key {
                    if let Some(TypeExpr::Fn(params, _)) = infer_map_lookup_texpr(obj, key, contracts) {
                        if args.len() != params.len() {
                            errors.push(AilError::new("E_STATIC", format!("node `{node}`: call to `{field}` expects {} args, got {}", params.len(), args.len())).with_node(node).with_line(line).with_hint(format!("contract field `{field}` is fixed-arity fn({})", params.iter().map(|t| t.show()).collect::<Vec<_>>().join(", "))));
                        } else {
                            for (i, pt) in params.iter().enumerate() {
                                if let (Some(want), Some(got)) = (simple_kind(pt), args.get(i).and_then(|a| infer_kind(a, contracts))) {
                                    if want != got {
                                        errors.push(AilError::new("E_STATIC", format!("node `{node}`: call to `{field}` parameter {} expects {want}, got {got}", i + 1)).with_node(node).with_line(line));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Expr::Lambda { params, ptypes, .. } = &**callee {
                if args.len() != params.len() {
                    errors.push(AilError::new("E_STATIC", format!("node `{node}`: lambda expects {} args, got {}", params.len(), args.len())).with_node(node).with_line(line).with_hint("lambdas in AIL have fixed arity; pass exactly the declared number of arguments"));
                } else {
                    for (i, pt) in ptypes.iter().enumerate() {
                        if let (Some(t), Some(a), Some(p)) = (pt, args.get(i), params.get(i)) {
                            if let (Some(want), Some(got)) = (simple_kind(t), infer_kind(a, contracts)) {
                                if want != got {
                                    errors.push(AilError::new("E_STATIC", format!("node `{node}`: lambda parameter `{p}` expects {want}, got {got}")).with_node(node).with_line(line));
                                }
                            }
                        }
                    }
                }
            }
            if let Expr::Ident(n) = &**callee {
                if !bound.iter().any(|b| b == n) && is_builtin(n) {
                    check_builtin_lambda_arg(n, args, node, line, contracts, errors);
                }
            }
            check_expr_static(callee, node, line, fn_arity, contracts, bound, errors);
            let hints = if let Expr::Ident(n) = &**callee {
                if !bound.iter().any(|b| b == n) && is_builtin(n) {
                    builtin_callback_hints(n, args, contracts)
                } else { Vec::new() }
            } else { Vec::new() };
            for (i, a) in args.iter().enumerate() {
                let hint = hints.iter().find(|(idx, _)| *idx == i).map(|(_, h)| h.clone());
                if let (Expr::Lambda { params, ptypes, body }, Some(h)) = (a, hint) {
                    check_lambda_with_hints(params, ptypes, body, &h, node, line, fn_arity, contracts, bound, errors);
                } else {
                    check_expr_static(a, node, line, fn_arity, contracts, bound, errors);
                }
            }
        }
        Expr::When { subject, arms } => {
            check_when_static(subject, arms, node, line, contracts, errors);
            check_expr_static(subject, node, line, fn_arity, contracts, bound, errors);
            for arm in arms {
                let mut b2 = bound.clone();
                pattern_bind_names(&arm.pattern, &mut b2);
                if let Some(g) = &arm.guard { check_expr_static(g, node, line, fn_arity, contracts, &mut b2, errors); }
                check_expr_static(&arm.body, node, line, fn_arity, contracts, &mut b2, errors);
            }
        }
        Expr::Lambda { params, ptypes, body } => {
            let mut b2 = bound.clone();
            b2.extend(params.iter().cloned());
            // Annotated parameters become locally typed for body checks (e.g. `when x { ... }`);
            // parameter names shadow any outer node/let contracts.
            let mut lc = contracts.clone();
            for p in params { lc.remove(p); }
            for (i, p) in params.iter().enumerate() {
                if let Some(Some(t)) = ptypes.get(i) { lc.insert(p.clone(), Some(t.clone())); }
            }
            check_expr_static(body, node, line, fn_arity, &lc, &mut b2, errors);
        }
        Expr::Let(n, v, body) => {
            check_expr_static(v, node, line, fn_arity, contracts, bound, errors);
            let mut b2 = bound.clone();
            b2.push(n.clone());
            let mut sc = contracts.clone();
            sc.remove(n);
            if let Expr::Lambda { params, ptypes, .. } = &**v {
                let pts: Vec<TypeExpr> = (0..params.len())
                    .map(|i| ptypes.get(i).and_then(|x| x.clone()).unwrap_or(TypeExpr::Any))
                    .collect();
                sc.insert(n.clone(), Some(TypeExpr::Fn(pts, Box::new(TypeExpr::Any))));
            }
            check_expr_static(body, node, line, fn_arity, &sc, &mut b2, errors);
        }
        Expr::List(xs) => for x in xs { check_expr_static(x, node, line, fn_arity, contracts, bound, errors); },
        Expr::Map(ps) => for (_, v) in ps { check_expr_static(v, node, line, fn_arity, contracts, bound, errors); },
        Expr::Index(a, b) | Expr::Binary(_, a, b) => {
            check_expr_static(a, node, line, fn_arity, contracts, bound, errors);
            check_expr_static(b, node, line, fn_arity, contracts, bound, errors);
        }
        Expr::Unary(_, x) => check_expr_static(x, node, line, fn_arity, contracts, bound, errors),
        Expr::Hole { must: Some(m), .. } => check_expr_static(m, node, line, fn_arity, contracts, bound, errors),
        _ => {}
    }
}

/// Advisory lint warning (never an error): unused lambda parameters, unused `let` bindings and
/// unused `when` pattern binds. Emitted by `ail check` in a separate `warnings` array.
#[derive(Debug, Clone)]
pub struct LintWarning {
    pub code: &'static str,
    pub node: String,
    pub line: usize,
    pub msg: String,
}

impl LintWarning {
    pub fn to_json(&self) -> String {
        format!("{{\"code\":\"{}\",\"node\":{},\"line\":{},\"msg\":{}}}",
            self.code, crate::value::json_quote(&self.node), self.line, crate::value::json_quote(&self.msg))
    }
}

/// Free identifiers of `e` that are not in `bound`.
fn free_idents(e: &Expr, bound: &mut Vec<String>, out: &mut HashSet<String>) {
    match e {
        Expr::Ident(n) => { if !bound.iter().any(|b| b == n) { out.insert(n.clone()); } }
        Expr::Nil | Expr::Bool(_) | Expr::Int(_) | Expr::Num(_) | Expr::Str(_) => {}
        Expr::List(xs) => for x in xs { free_idents(x, bound, out); },
        Expr::Map(ps) => for (_, v) in ps { free_idents(v, bound, out); },
        Expr::Call(f, args) => { free_idents(f, bound, out); for a in args { free_idents(a, bound, out); } }
        Expr::Index(a, b) => { free_idents(a, bound, out); free_idents(b, bound, out); }
        Expr::Unary(_, x) => free_idents(x, bound, out),
        Expr::Binary(_, a, b) => { free_idents(a, bound, out); free_idents(b, bound, out); }
        Expr::Lambda { params, body, .. } => {
            let n = bound.len();
            bound.extend(params.iter().cloned());
            free_idents(body, bound, out);
            bound.truncate(n);
        }
        Expr::Hole { must: Some(m), .. } => free_idents(m, bound, out),
        Expr::Hole { .. } => {}
        Expr::When { subject, arms } => {
            free_idents(subject, bound, out);
            for a in arms {
                let n = bound.len();
                pattern_bind_names(&a.pattern, bound);
                if let Some(g) = &a.guard { free_idents(g, bound, out); }
                free_idents(&a.body, bound, out);
                bound.truncate(n);
            }
        }
        Expr::Let(name, val, body) => {
            free_idents(val, bound, out);
            let n = bound.len();
            bound.push(name.clone());
            free_idents(body, bound, out);
            bound.truncate(n);
        }
    }
}

fn free_of(e: &Expr, bound: &[String]) -> HashSet<String> {
    let mut b = bound.to_vec();
    let mut out = HashSet::new();
    free_idents(e, &mut b, &mut out);
    out
}

fn lint_expr(e: &Expr, node: &str, line: usize, bound: &[String], out: &mut Vec<LintWarning>) {
    match e {
        Expr::Lambda { params, body, .. } => {
            let mut b: Vec<String> = bound.to_vec();
            b.extend(params.iter().cloned());
            for (i, p) in params.iter().enumerate() {
                if p.starts_with('_') { continue; }
                // a parameter is used when it occurs free in the body once every *other*
                // parameter is bound (it is its own binding, so it must stay free to count)
                let mut other: Vec<String> = bound.to_vec();
                other.extend(params.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, q)| q.clone()));
                if !free_of(body, &other).contains(p) {
                    out.push(LintWarning { code: "W_UNUSED", node: node.to_string(), line, msg: format!("unused lambda parameter `{p}`") });
                }
            }
            lint_expr(body, node, line, &b, out);
        }
        Expr::Let(name, val, body) => {
            lint_expr(val, node, line, bound, out);
            if !name.starts_with('_') && !free_of(body, bound).contains(name) {
                out.push(LintWarning { code: "W_UNUSED", node: node.to_string(), line, msg: format!("unused let binding `{name}`") });
            }
            let mut b: Vec<String> = bound.to_vec();
            b.push(name.clone());
            lint_expr(body, node, line, &b, out);
        }
        Expr::When { subject, arms } => {
            lint_expr(subject, node, line, bound, out);
            for a in arms {
                let mut b: Vec<String> = bound.to_vec();
                pattern_bind_names(&a.pattern, &mut b);
                let binds = b[bound.len()..].to_vec();
                let mut used = HashSet::new();
                if let Some(g) = &a.guard { used.extend(free_of(g, bound)); }
                used.extend(free_of(&a.body, bound));
                for name in &binds {
                    if !name.starts_with('_') && !used.contains(name) {
                        out.push(LintWarning { code: "W_UNUSED", node: node.to_string(), line, msg: format!("unused `when` binding `{name}`") });
                    }
                }
                if let Some(g) = &a.guard { lint_expr(g, node, line, &b, out); }
                lint_expr(&a.body, node, line, &b, out);
            }
        }
        Expr::List(xs) => for x in xs { lint_expr(x, node, line, bound, out); },
        Expr::Map(ps) => for (_, v) in ps { lint_expr(v, node, line, bound, out); },
        Expr::Call(f, args) => { lint_expr(f, node, line, bound, out); for a in args { lint_expr(a, node, line, bound, out); } }
        Expr::Index(a, b) => { lint_expr(a, node, line, bound, out); lint_expr(b, node, line, bound, out); }
        Expr::Unary(_, x) => lint_expr(x, node, line, bound, out),
        Expr::Binary(_, a, b) => { lint_expr(a, node, line, bound, out); lint_expr(b, node, line, bound, out); }
        Expr::Hole { must: Some(m), .. } => lint_expr(m, node, line, bound, out),
        Expr::Nil | Expr::Bool(_) | Expr::Int(_) | Expr::Num(_) | Expr::Str(_) | Expr::Ident(_) | Expr::Hole { .. } => {}
    }
}

pub fn lint_plan(plan: &Plan) -> Vec<LintWarning> {
    let mut out = Vec::new();
    for n in &plan.nodes {
        lint_expr(&n.expr, &n.name, n.line, &[], &mut out);
    }
    out
}

pub fn static_check(plan: &Plan) -> Vec<AilError> {
    let mut errors = Vec::new();
    let mut names = HashSet::new();
    for n in &plan.nodes {
        if !names.insert(n.name.clone()) {
            errors.push(AilError::new("E_STATIC", format!("duplicate node: {}", n.name)).with_node(&n.name).with_line(n.line));
        }
    }
    for n in &plan.nodes {
        let mut refs = BTreeSet::new();
        collect_refs(&n.expr, &mut Vec::new(), &mut refs);
        for r in refs {
            if !names.contains(&r) && !is_builtin(&r) {
                let hint = suggest_name(&r, names.iter().map(|s| s.as_str()).chain(BUILTINS.iter().copied()))
                    .map(|s| format!(" (did you mean `{s}`?)"))
                    .unwrap_or_default();
                errors.push(AilError::new("E_STATIC", format!("unbound name: {r}{hint}")).with_node(&n.name).with_line(n.line));
            }
        }
    }
    // Conservative static contract check: primitive kinds plus literal list/map shapes against
    // nested record / list / map / union / optional contracts.
    let contract_map: BTreeMap<String, Option<TypeExpr>> = plan.nodes.iter().map(|n| (n.name.clone(), n.contract.clone())).collect();
    // Propagate sound inferred types to contract-less nodes (literals, builtins with fixed kinds,
    // container element kinds) so downstream contract and `when` checks can use them. Declared
    // contracts always win; a few fixpoint passes follow chains like xs = [...] -> filter(xs, f).
    let mut check_map: BTreeMap<String, Option<TypeExpr>> = contract_map.clone();
    for _ in 0..4 {
        let mut changed = false;
        for n in &plan.nodes {
            if !matches!(check_map.get(&n.name), None | Some(None)) { continue; }
            if let Some(t) = infer_type_of(&n.expr, &check_map) {
                check_map.insert(n.name.clone(), Some(t));
                changed = true;
            }
        }
        if !changed { break; }
    }
    for n in &plan.nodes {
        if let Some(ct) = &n.contract {
            if let ShapeRes::Bad(msg) = contract_shape_check(ct, &n.expr, &check_map) {
                errors.push(AilError::new(
                    "E_STATIC",
                    format!("node `{}`: {msg}", n.name),
                ).with_node(&n.name).with_line(n.line));
            }
        }
    }
    // Lambda-call arity and `when` exhaustiveness / no-match checks.
    let fn_arity: BTreeMap<String, (usize, Vec<Option<TypeExpr>>)> = plan.nodes.iter().filter_map(|n| {
        if let Some(TypeExpr::Fn(args, _)) = &n.contract {
            return Some((n.name.clone(), (args.len(), args.iter().map(|t| Some(t.clone())).collect())));
        }
        match &n.expr {
            Expr::Lambda { params, ptypes, .. } => Some((n.name.clone(), (params.len(), ptypes.clone()))),
            _ => None,
        }
    }).collect();
    for n in &plan.nodes {
        let mut bound_names: Vec<String> = Vec::new();
        check_expr_static(&n.expr, &n.name, n.line, &fn_arity, &check_map, &mut bound_names, &mut errors);
    }
    // Effect-conflict check: two nodes writing the same literal path with no ordering path between them.
    let mut deps_map: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for n in &plan.nodes {
        deps_map.insert(n.name.clone(), node_dep_refs(n).into_iter().filter(|r| names.contains(r)).collect());
    }
    let reaches = |from: &str, to: &str| -> bool {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut stack = vec![from];
        while let Some(cur) = stack.pop() {
            if let Some(ds) = deps_map.get(cur) {
                for d in ds {
                    if d == to { return true; }
                    if seen.insert(d.as_str()) { stack.push(d.as_str()); }
                }
            }
        }
        false
    };
    // file effects per node (nested calls included): (node, "write"|"read", path-key)
    let mut effects: Vec<(String, &'static str, PathKey)> = Vec::new();
    for n in &plan.nodes {
        let mut node_effects: Vec<(&'static str, PathKey)> = Vec::new();
        collect_file_effects(&n.expr, &mut node_effects);
        for (kind, key) in node_effects {
            effects.push((n.name.clone(), kind, key));
        }
    }
    let line_of = |name: &str| plan.nodes.iter().find(|n| n.name == name).map(|n| n.line).unwrap_or(0);
    for i in 0..effects.len() {
        for j in (i + 1)..effects.len() {
            let (na, ka, pa) = &effects[i];
            let (nb, kb, pb) = &effects[j];
            if na == nb { continue; }
            if *ka == "read" && *kb == "read" { continue; }
            let same = pa == pb;
            let dir_conflict = match (*ka, *kb) {
                ("dir", "write") => path_within(pa, pb),
                ("write", "dir") => path_within(pb, pa),
                _ => false,
            };
            if !same && !dir_conflict { continue; }
            if reaches(nb, na) || reaches(na, nb) { continue; }
            let msg = if dir_conflict && !same {
                if *ka == "dir" {
                    format!("effect conflict: `{nb}` writes {} inside directory {} scanned by `{na}` and is not ordered after it; derive the glob root from the written path (e.g. parent(path)) or add a data dependency", describe_path_key(pb), describe_path_key(pa))
                } else {
                    format!("effect conflict: `{nb}` scans directory {} containing a write from `{na}` and is not ordered after it; derive the glob root from the written path (e.g. parent(path)) or add a data dependency", describe_path_key(pb))
                }
            } else if *ka == "write" && *kb == "write" {
                format!("effect conflict: `{nb}` writes {} and is not ordered after `{na}`; add a data dependency", describe_path_key(pb))
            } else if *ka == "write" && *kb == "read" {
                format!("effect conflict: `{nb}` reads {} and is not ordered after `{na}` writes it; fix: bind the write to a named node (`w = write_file(...)`) and read from `w` instead of the original path", describe_path_key(pb))
            } else if *ka == "dir" && *kb == "read" {
                format!("effect conflict: `{nb}` reads {} and is not ordered after `{na}` scans the directory; add a data dependency", describe_path_key(pb))
            } else {
                format!("effect conflict: `{nb}` uses {} and is not ordered after `{na}` uses it; add a data dependency", describe_path_key(pb))
            };
            errors.push(AilError::new("E_EFFECT", msg).with_node(nb).with_line(line_of(nb)));
        }
    }
    errors
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn suggest_name<'a>(name: &str, candidates: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let max_d = (name.chars().count() / 3).max(2);
    candidates
        .map(|c| (levenshtein(name, c), c))
        .filter(|(d, c)| *d <= max_d && *d < name.chars().count().max(c.chars().count()))
        .min_by_key(|(d, _)| *d)
        .map(|(_, c)| c)
}

/// Structural compatibility between two contract types (for node references whose contract is
/// already declared): Ok = every value of `other` satisfies `ct`, Bad = definitely incompatible,
/// Unknown = cannot tell statically (e.g. optional/union/alias).
fn contract_compat(ct: &TypeExpr, other: &TypeExpr) -> ShapeRes {
    if matches!(ct, TypeExpr::Any) { return ShapeRes::Ok; }
    match ct {
        TypeExpr::Optional(inner) => {
            if matches!(other, TypeExpr::Nil) { return ShapeRes::Ok; }
            if let TypeExpr::Optional(o2) = other { return contract_compat(inner, o2); }
            contract_compat(inner, other)
        }
        TypeExpr::Union(parts) => {
            let mut all_bad = true;
            for p in parts {
                match contract_compat(p, other) {
                    ShapeRes::Ok => return ShapeRes::Ok,
                    ShapeRes::Unknown => all_bad = false,
                    ShapeRes::Bad(_) => {}
                }
            }
            if all_bad { ShapeRes::Bad(format!("contract {} matches none of the union alternatives for value of type {}", ct.show(), other.show())) }
            else { ShapeRes::Unknown }
        }
        _ => match other {
            TypeExpr::Any | TypeExpr::Named(_) => ShapeRes::Unknown,
            TypeExpr::Optional(o2) => match contract_compat(ct, o2) {
                ShapeRes::Bad(m) => ShapeRes::Bad(m),
                _ => ShapeRes::Unknown,
            },
            TypeExpr::Union(parts) => {
                let mut any_ok = false;
                for p in parts {
                    match contract_compat(ct, p) {
                        ShapeRes::Bad(_) => {}
                        ShapeRes::Ok => { any_ok = true; }
                        ShapeRes::Unknown => return ShapeRes::Unknown,
                    }
                }
                if any_ok { ShapeRes::Unknown }
                else { ShapeRes::Bad(format!("contract {} cannot accept a value of type {}", ct.show(), other.show())) }
            }
            _ => {
                if let (Some(want), Some(got)) = (simple_kind(ct), simple_kind(other)) {
                    if want != got { return ShapeRes::Bad(format!("contract {} wants {want}, expression is {got}", ct.show())); }
                } else if matches!(other, TypeExpr::Number | TypeExpr::String | TypeExpr::Bytes | TypeExpr::Buffer | TypeExpr::Bool | TypeExpr::Nil) {
                    return ShapeRes::Bad(format!("contract {} wants {}, expression is {}", ct.show(), ct.show(), other.show()));
                }
                match (ct, other) {
                    (TypeExpr::List(a), TypeExpr::List(b)) => match (a.as_deref(), b.as_deref()) {
                        (None, _) => ShapeRes::Ok,
                        (Some(at), Some(bt)) => match contract_compat(at, bt) {
                            ShapeRes::Bad(m) => ShapeRes::Bad(format!("contract {} element: {m}", ct.show())),
                            other => other,
                        },
                        (Some(_), None) => ShapeRes::Unknown,
                    },
                    (TypeExpr::Map(kv), TypeExpr::Map(okv)) => match (kv.as_ref(), okv.as_ref()) {
                        (None, _) => ShapeRes::Ok,
                        (Some((_, vt)), Some((okt, ort))) => {
                            if !kt_is_string(okt) { return ShapeRes::Bad(format!("contract {}: value keys may not be strings ({})", ct.show(), okt.show())); }
                            match contract_compat(vt, ort) {
                                ShapeRes::Bad(m) => ShapeRes::Bad(format!("contract {} value: {m}", ct.show())),
                                other => other,
                            }
                        }
                        (Some(_), None) => ShapeRes::Unknown,
                    },
                    (TypeExpr::Fn(want_args, want_ret), TypeExpr::Fn(got_args, got_ret)) => {
                        if want_args.len() != got_args.len() {
                            return ShapeRes::Bad(format!("contract {} wants {} parameter(s), expression fn has {}", ct.show(), want_args.len(), got_args.len()));
                        }
                        let mut unknown = false;
                        for (i, (wa, ga)) in want_args.iter().zip(got_args.iter()).enumerate() {
                            match contract_compat(ga, wa) {
                                ShapeRes::Bad(m) => return ShapeRes::Bad(format!("contract {} at parameter {}: {m}", ct.show(), i + 1)),
                                ShapeRes::Unknown => unknown = true,
                                ShapeRes::Ok => {}
                            }
                        }
                        match contract_compat(want_ret, got_ret) {
                            ShapeRes::Bad(m) => return ShapeRes::Bad(format!("contract {} return: {m}", ct.show())),
                            ShapeRes::Unknown => unknown = true,
                            ShapeRes::Ok => {}
                        }
                        if unknown { ShapeRes::Unknown } else { ShapeRes::Ok }
                    }
                    (TypeExpr::Fn(..), _) => ShapeRes::Bad(format!("contract {} wants fn, expression is {}", ct.show(), other.show())),
                    (TypeExpr::Record(_) | TypeExpr::Interface(_), TypeExpr::Record(_) | TypeExpr::Interface(_)) => {
                        let fields = type_fields(ct).unwrap();
                        let ofields = type_fields(other).unwrap();
                        for (f, fty) in fields {
                            match ofields.iter().find(|(k, _)| *k == f) {
                                None => return ShapeRes::Bad(format!("contract {}: value is missing field `{}`", ct.show(), f)),
                                Some((_, ofty)) => {
                                    if let ShapeRes::Bad(m) = contract_compat(fty, *ofty) {
                                        return ShapeRes::Bad(format!("contract {} at field `{}`: {m}", ct.show(), f));
                                    }
                                }
                            }
                        }
                        ShapeRes::Ok
                    }
                    (TypeExpr::Record(_) | TypeExpr::Interface(_), TypeExpr::Map(kv)) => match kv.as_ref() {
                        Some((kt, vt)) => {
                            if !kt_is_string(kt) { return ShapeRes::Bad(format!("contract {}: map keys must be strings", ct.show())); }
                            let fields = type_fields(ct).unwrap();
                            for (f, fty) in fields {
                                if let ShapeRes::Bad(m) = contract_compat(fty, vt) {
                                    return ShapeRes::Bad(format!("contract {} at field `{}`: {m}", ct.show(), f));
                                }
                            }
                            ShapeRes::Unknown
                        }
                        None => ShapeRes::Unknown,
                    },
                    (TypeExpr::Map(kv), TypeExpr::Record(_) | TypeExpr::Interface(_)) => match kv.as_ref() {
                        Some((kt, vt)) => {
                            if !kt_is_string(kt) { return ShapeRes::Bad(format!("contract {}: map keys must be strings", ct.show())); }
                            let ofields = type_fields(other).unwrap();
                            for (f, ofty) in ofields {
                                if let ShapeRes::Bad(m) = contract_compat(vt, ofty) {
                                    return ShapeRes::Bad(format!("contract {} at key `{}`: {m}", ct.show(), f));
                                }
                            }
                            ShapeRes::Ok
                        }
                        None => ShapeRes::Unknown,
                    },
                    _ => ShapeRes::Unknown,
                }
            }
        }
    }
}

fn kt_is_string(t: &TypeExpr) -> bool { t.matches(&Value::str("k")) }

/// Flattened fields of a record/interface contract (resolved interfaces contain only fields).
fn type_fields(t: &TypeExpr) -> Option<Vec<(&str, &TypeExpr)>> {
    match t {
        TypeExpr::Record(fs) => Some(fs.iter().map(|(k, v)| (k.as_str(), v)).collect()),
        TypeExpr::Interface(ms) => Some(ms.iter().filter_map(|m| match m {
            crate::ast::InterfaceMember::Field(k, v) => Some((k.as_str(), v)),
            crate::ast::InterfaceMember::Embed(_) => None,
        }).collect()),
        _ => None,
    }
}

enum ShapeRes { Ok, Unknown, Bad(String) }

/// Conservative static shape check of a literal expression against a contract.
/// Ok = definitely satisfies; Bad(msg) = definitely violates (always E_CONTRACT at runtime);
/// Unknown = needs runtime values, never reported.
fn contract_shape_check(ct: &TypeExpr, expr: &Expr, contracts: &BTreeMap<String, Option<TypeExpr>>) -> ShapeRes {
    if let Expr::Ident(n) = expr {
        if let Some(ot) = contracts.get(n).and_then(|c| c.as_ref()) {
            match contract_compat(ct, ot) {
                ShapeRes::Ok => return ShapeRes::Ok,
                ShapeRes::Bad(m) => return ShapeRes::Bad(m),
                ShapeRes::Unknown => {}
            }
        }
    }
    match ct {
        TypeExpr::Any => ShapeRes::Ok,
        TypeExpr::Named(_) => ShapeRes::Unknown,
        TypeExpr::Fn(params, ret) => {
            match expr {
                Expr::Lambda { params: lp, ptypes, body } => {
                    if lp.len() != params.len() {
                        return ShapeRes::Bad(format!("contract {} expects {} parameter(s), lambda has {}", ct.show(), params.len(), lp.len()));
                    }
                    let mut lc = contracts.clone();
                    for (i, p) in lp.iter().enumerate() {
                        let want = &params[i];
                        if let Some(Some(got)) = ptypes.get(i) {
                            match contract_compat(got, want) {
                                ShapeRes::Bad(m) => return ShapeRes::Bad(format!("contract {} at parameter `{}`: {m}", ct.show(), p)),
                                _ => { lc.insert(p.clone(), Some(got.clone())); }
                            }
                        } else {
                            lc.insert(p.clone(), Some(want.clone()));
                        }
                    }
                    if let ShapeRes::Bad(m) = contract_shape_check(ret, body, &lc) {
                        return ShapeRes::Bad(format!("contract {} return: {m}", ct.show()));
                    }
                    ShapeRes::Ok
                }
                _ => match infer_kind(expr, contracts) {
                    Some("fn") => ShapeRes::Unknown,
                    Some(got) => ShapeRes::Bad(format!("contract {} wants fn, expression is {got}", ct.show())),
                    None => ShapeRes::Unknown,
                },
            }
        }
        TypeExpr::Number | TypeExpr::String | TypeExpr::Bytes | TypeExpr::Buffer | TypeExpr::Bool | TypeExpr::Nil => {
            match (simple_kind(ct), infer_kind(expr, contracts)) {
                (Some(want), Some(got)) if want == got => ShapeRes::Ok,
                (Some(want), Some(got)) => ShapeRes::Bad(format!("contract {} wants {want}, expression is {got}", ct.show())),
                _ => ShapeRes::Unknown,
            }
        }
        TypeExpr::Optional(inner) => {
            if matches!(expr, Expr::Nil) { return ShapeRes::Ok; }
            contract_shape_check(inner, expr, contracts)
        }
        TypeExpr::Union(parts) => {
            let mut unknown = false;
            let mut bads: Vec<String> = Vec::new();
            for p in parts {
                match contract_shape_check(p, expr, contracts) {
                    ShapeRes::Ok => return ShapeRes::Ok,
                    ShapeRes::Unknown => unknown = true,
                    ShapeRes::Bad(m) => bads.push(m),
                }
            }
            if unknown || bads.is_empty() { ShapeRes::Unknown }
            else { ShapeRes::Bad(format!("contract {} matches none of the union alternatives ({})", ct.show(), bads.join("; "))) }
        }
        TypeExpr::List(elem) => {
            if let Expr::List(items) = expr {
                if let Some(et) = elem.as_deref() {
                    for (i, it) in items.iter().enumerate() {
                        if let ShapeRes::Bad(m) = contract_shape_check(et, it, contracts) {
                            return ShapeRes::Bad(format!("contract {} at item {}: {m}", ct.show(), i + 1));
                        }
                    }
                }
                return ShapeRes::Ok;
            }
            match infer_kind(expr, contracts) {
                Some("list") => {
                    if let Some(et) = elem.as_deref() {
                        if let (Some(want), Some(got)) = (simple_kind(et), infer_elem_kind(expr, contracts)) {
                            if want != got {
                                return ShapeRes::Bad(format!("contract {} wants list of {want}, expression yields list of {got}", ct.show()));
                            }
                        }
                    }
                    ShapeRes::Ok
                }
                Some(got) => ShapeRes::Bad(format!("contract {} wants list, expression is {got}", ct.show())),
                None => ShapeRes::Unknown,
            }
        }
        TypeExpr::Map(kv) => {
            if let Expr::Map(fields) = expr {
                if let Some((kt, vt)) = kv {
                    if !kt.matches(&Value::str("k")) {
                        return ShapeRes::Bad(format!("contract {}: map keys must be strings (loses key contract {})", ct.show(), kt.show()));
                    }
                    for (k, v) in fields {
                        if let ShapeRes::Bad(m) = contract_shape_check(vt, v, contracts) {
                            return ShapeRes::Bad(format!("contract {} at key `{}`: {m}", ct.show(), k));
                        }
                    }
                }
                return ShapeRes::Ok;
            }
            match infer_kind(expr, contracts) {
                Some("map") => {
                    if let Some((_, vt)) = kv {
                        if let (Some(want), Some(got)) = (simple_kind(vt), infer_map_val_kind(expr, contracts)) {
                            if want != got {
                                return ShapeRes::Bad(format!("contract {} wants map values of {want}, expression yields map values of {got}", ct.show()));
                            }
                        }
                    }
                    ShapeRes::Ok
                }
                Some(got) => ShapeRes::Bad(format!("contract {} wants map, expression is {got}", ct.show())),
                None => ShapeRes::Unknown,
            }
        }
        TypeExpr::Record(_) | TypeExpr::Interface(_) => {
            let fields = type_fields(ct).unwrap();
            if let Expr::Map(ps) = expr {
                for (f, fty) in fields {
                    match ps.iter().find(|(k, _)| k.as_str() == f) {
                        None => return ShapeRes::Bad(format!("contract {}: record literal is missing field `{}`", ct.show(), f)),
                        Some((_, fv)) => {
                            if let ShapeRes::Bad(m) = contract_shape_check(fty, fv, contracts) {
                                return ShapeRes::Bad(format!("contract {} at field `{}`: {m}", ct.show(), f));
                            }
                        }
                    }
                }
                return ShapeRes::Ok;
            }
            if let Expr::Ident(n) = expr {
                if let Some(Some(ct2)) = contracts.get(n) {
                    if ct2 == ct { return ShapeRes::Ok; }
                }
            }
            match infer_kind(expr, contracts) {
                Some("map") => ShapeRes::Ok,
                Some(got) => ShapeRes::Bad(format!("contract {} wants map, expression is {got}", ct.show())),
                None => ShapeRes::Unknown,
            }
        }
    }
}

fn simple_kind(t: &TypeExpr) -> Option<&'static str> {
    match t {
        TypeExpr::Number => Some("number"),
        TypeExpr::String => Some("string"),
        TypeExpr::Bytes => Some("bytes"),
        TypeExpr::Buffer => Some("buffer"),
        TypeExpr::Bool => Some("bool"),
        TypeExpr::Nil => Some("nil"),
        TypeExpr::List(_) => Some("list"),
        TypeExpr::Map(_) | TypeExpr::Record(_) | TypeExpr::Interface(_) => Some("map"),
        TypeExpr::Fn(..) => Some("fn"),
        _ => None,
    }
}

fn infer_kind(expr: &Expr, contracts: &BTreeMap<String, Option<TypeExpr>>) -> Option<&'static str> {
    match expr {
        Expr::Str(_) => Some("string"),
        Expr::Int(_) | Expr::Num(_) => Some("number"),
        Expr::Bool(_) => Some("bool"),
        Expr::Nil => Some("nil"),
        Expr::List(_) => Some("list"),
        Expr::Map(_) => Some("map"),
        Expr::Lambda { .. } => Some("fn"),
        Expr::Hole { contract, .. } => simple_kind(contract),
        Expr::Unary(op, _) if op == "!" => Some("bool"),
        Expr::Unary(op, _) if op == "-" => Some("number"),
        Expr::Binary(op, a, b) if matches!(op.as_str(), "+" | "-" | "*" | "/" | "%") => {
            let ka = infer_kind(a, contracts);
            let kb = infer_kind(b, contracts);
            if ka == Some("number") && kb == Some("number") { Some("number") }
            else if op == "+" && ka == Some("string") && kb == Some("string") { Some("string") }
            else { None }
        }
        Expr::Binary(op, _, _) if matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=" | "&&" | "||") => Some("bool"),
        Expr::Ident(name) => contracts.get(name).and_then(|c| c.as_ref()).and_then(simple_kind),
        Expr::Let(_, _, body) => infer_kind(body, contracts),
        Expr::Call(f, args) => match &**f {
            Expr::Ident(n) if matches!(n.as_str(), "read_bytes" | "read_bytes_range" | "bytes_from_text" | "bytes_slice" | "read_stdin_bytes" | "bytes_from_f64" | "bytes_from_f32" | "b64_decode_bytes" | "hex_decode_bytes" | "zlib_compress_bytes" | "zlib_decompress_bytes" | "sha512" | "random_bytes" | "aes_cbc_encrypt" | "aes_cbc_decrypt" | "chacha20_xor" | "chacha20_poly1305_decrypt" | "gzip_compress_bytes" | "gzip_decompress_bytes" | "x25519" | "ed25519_public" | "ed25519_sign" | "poly1305" | "ipv4_packet_build" | "udp_packet_build" | "icmp_echo_build") => Some("bytes"),
            Expr::Ident(n) if matches!(n.as_str(), "ed25519_verify" | "rsa_verify_sha256" | "ecdsa_p256_verify" | "ecdsa_p521_verify" | "shared_state_delete" | "raw_close") => Some("bool"),
            Expr::Ident(n) if matches!(n.as_str(), "str" | "json" | "type" | "upper" | "lower" | "trim" | "replace" | "join" | "read_file" | "b64_encode" | "hex_encode" | "url_encode" | "systemd_unit") => Some("string"),
            Expr::Ident(n) if matches!(n.as_str(), "len" | "sum" | "file_size" | "abs" | "floor" | "ceil" | "round" | "sqrt" | "int" | "count_lines" | "crc32" | "find_index" | "shared_state_incr" | "checksum16" | "raw_socket_open" | "raw_send_to") => Some("number"),
            Expr::Ident(n) if matches!(n.as_str(), "split" | "lines" | "keys" | "entries" | "values" | "range" | "sort" | "map" | "filter" | "glob" | "args" | "uniq" | "rev" | "flat_map" | "ffi_define_structs") => Some("list"),
            Expr::Ident(n) if matches!(n.as_str(), "put" | "merge" | "parse_query" | "parse_url" | "date_parts" | "dict_to_map" | "ffi_parse_header" | "ffi_load_header" | "daemonize" | "shared_state_set" | "shared_state_update" | "shared_state_list" | "shared_state_tx" | "shared_state_wait" | "ipv4_packet_parse" | "udp_packet_parse" | "icmp_packet_parse" | "raw_recv_from") => Some("map"),
            Expr::Ident(n) if matches!(n.as_str(), "get" | "get_or") => {
                match (args.first(), args.get(1)) {
                    (Some(m), Some(k)) => {
                        if let Some(t) = infer_map_lookup_texpr(m, k, contracts).and_then(|t| simple_kind(&t)) {
                            Some(t)
                        } else if n == "get_or" {
                            args.get(2).and_then(|d| infer_kind(d, contracts))
                        } else {
                            None
                        }
                    }
                    _ => None,
                }
            }
            _ => None,
        },
        Expr::When { arms, .. } => {
            let mut k: Option<&'static str> = None;
            for a in arms {
                let ak = infer_kind(&a.body, contracts)?;
                match k {
                    None => k = Some(ak),
                    Some(prev) if prev == ak => {}
                    _ => return None,
                }
            }
            k
        }
        _ => None,
    }
}

/// Element type of a list-valued expression when it can be inferred statically
/// (literals, list contracts, and builtins whose result element type is fixed or inherited).
fn infer_elem_texpr(expr: &Expr, contracts: &BTreeMap<String, Option<TypeExpr>>) -> Option<TypeExpr> {
    match expr {
        Expr::List(items) => {
            let mut first: Option<TypeExpr> = None;
            for it in items {
                let t = infer_type_of(it, contracts)?;
                match &first {
                    None => first = Some(t),
                    Some(prev) if *prev == t => {}
                    _ => return None,
                }
            }
            first
        }
        Expr::Ident(n) => match contracts.get(n).and_then(|c| c.as_ref()) {
            Some(TypeExpr::List(Some(et))) => Some((**et).clone()),
            _ => None,
        },
        Expr::Call(callee, args) => {
            if let Expr::Ident(f) = &**callee {
                match f.as_str() {
                    "split" | "lines" | "keys" | "args" | "glob" => Some(TypeExpr::String),
                    "range" | "bytes_to_ints" => Some(TypeExpr::Number),
                    "filter" | "sort" | "sort_by" | "uniq" | "rev" | "slice" => infer_elem_texpr(args.first()?, contracts),
                    "map" => match args.get(1) {
                        Some(Expr::Lambda { params, ptypes, body }) => {
                            let mut lc = contracts.clone();
                            if let (Some(p), Some(Some(t))) = (params.first(), ptypes.first()) {
                                lc.insert(p.clone(), Some(t.clone()));
                            } else if let Some(p) = params.first() {
                                if let Some(t) = args.first().and_then(|a| infer_elem_texpr(a, contracts)) {
                                    lc.insert(p.clone(), Some(t));
                                }
                            }
                            infer_type_of(body, &lc)
                        }
                        _ => None,
                    },
                    "values" => args.first().and_then(|m| infer_map_val_texpr(m, contracts)),
                    "get" | "get_or" => match (args.first(), args.get(1)) {
                        (Some(m), Some(k)) => match infer_map_lookup_texpr(m, k, contracts) {
                            Some(TypeExpr::List(Some(et))) => Some(*et),
                            _ => None,
                        },
                        _ => None,
                    },
                    _ => None,
                }
            } else { None }
        }
        _ => None,
    }
}

/// Element kind of a list-valued expression when it can be inferred statically.
fn infer_elem_kind(expr: &Expr, contracts: &BTreeMap<String, Option<TypeExpr>>) -> Option<&'static str> {
    infer_elem_texpr(expr, contracts).and_then(|t| simple_kind(&t))
}

/// Value type of a map-valued expression when statically known.
fn infer_map_val_texpr(expr: &Expr, contracts: &BTreeMap<String, Option<TypeExpr>>) -> Option<TypeExpr> {
    match expr {
        Expr::Map(fields) => {
            let mut first: Option<TypeExpr> = None;
            for (_, v) in fields {
                let t = infer_type_of(v, contracts)?;
                match &first {
                    None => first = Some(t),
                    Some(prev) if *prev == t => {}
                    _ => return None,
                }
            }
            first
        }
        Expr::Ident(n) => match contracts.get(n).and_then(|c| c.as_ref()) {
            Some(TypeExpr::Map(Some((_, vt)))) => Some((**vt).clone()),
            Some(t @ (TypeExpr::Record(_) | TypeExpr::Interface(_))) => {
                let fields = type_fields(t)?;
                let mut first: Option<TypeExpr> = None;
                for (_, ft) in fields {
                    match &first {
                        None => first = Some(ft.clone()),
                        Some(prev) if *prev == *ft => {}
                        _ => return None,
                    }
                }
                first
            }
            _ => None,
        },
        Expr::Call(callee, args) => {
            if let Expr::Ident(f) = &**callee {
                match f.as_str() {
                    "parse_query" | "parse_url" => Some(TypeExpr::String),
                    "date_parts" => Some(TypeExpr::Number),
                    "put" if args.len() == 3 => {
                        let vt = infer_type_of(&args[2], contracts)?;
                        if matches!(&args[0], Expr::Map(f) if f.is_empty()) { return Some(vt); }
                        let base = infer_map_val_texpr(&args[0], contracts)?;
                        if base == vt { Some(vt) } else { None }
                    }
                    "merge" if args.len() == 2 => {
                        let a = infer_map_val_texpr(&args[0], contracts)?;
                        let b = infer_map_val_texpr(&args[1], contracts)?;
                        if a == b { Some(a) } else { None }
                    }
                    _ => None,
                }
            } else { None }
        }
        _ => None,
    }
}

/// Value kind of a map-valued expression when statically known.
fn infer_map_val_kind(expr: &Expr, contracts: &BTreeMap<String, Option<TypeExpr>>) -> Option<&'static str> {
    infer_map_val_texpr(expr, contracts).and_then(|t| simple_kind(&t))
}

/// Type of `get(m, k)` / `get_or(m, k, d)` when statically known: map contracts work for any
/// key expression; record contracts and map literals resolve literal keys precisely; `put`
/// and nested `get` are followed.
fn infer_map_lookup_texpr(m: &Expr, k: &Expr, contracts: &BTreeMap<String, Option<TypeExpr>>) -> Option<TypeExpr> {
    if let (Expr::Ident(n), Expr::Str(key)) = (m, k) {
        if let Some(ct) = contracts.get(n).and_then(|c| c.as_ref()) {
            if matches!(ct, TypeExpr::Record(_) | TypeExpr::Interface(_)) {
                if let Some(fields) = type_fields(ct) {
                    if let Some((_, ft)) = fields.iter().find(|(f, _)| *f == key.as_str()) { return Some((*ft).clone()); }
                }
                return None;
            }
        }
    }
    if let (Expr::Map(fields), Expr::Str(key)) = (m, k) {
        if let Some((_, v)) = fields.iter().find(|(fk, _)| fk.as_str() == key.as_str()) { return infer_type_of(v, contracts); }
    }
    if let Expr::Call(callee, args) = m {
        if let Expr::Ident(f) = &**callee {
            if f == "put" && args.len() == 3 {
                if let (Expr::Str(k2), Expr::Str(key)) = (&args[1], k) {
                    if k2 == key { return infer_type_of(&args[2], contracts); }
                }
                return infer_map_lookup_texpr(&args[0], k, contracts);
            }
            if (f == "get" || f == "get_or") && args.len() >= 2 {
                let inner = infer_map_lookup_texpr(&args[0], &args[1], contracts)?;
                if let TypeExpr::Map(Some((_, vt))) = inner { return Some(*vt); }
                return None;
            }
        }
    }
    infer_map_val_texpr(m, contracts)
}

fn kind_to_texpr(k: &str) -> Option<TypeExpr> {
    match k {
        "string" => Some(TypeExpr::String),
        "number" => Some(TypeExpr::Number),
        "bool" => Some(TypeExpr::Bool),
        "bytes" => Some(TypeExpr::Bytes),
        "buffer" => Some(TypeExpr::Buffer),
        "nil" => Some(TypeExpr::Nil),
        _ => None,
    }
}

/// Sound type of an expression for static propagation to contract-less nodes.
fn infer_type_of(expr: &Expr, contracts: &BTreeMap<String, Option<TypeExpr>>) -> Option<TypeExpr> {
    if let Expr::Lambda { params, ptypes, body } = expr {
        let mut lc = contracts.clone();
        let mut args = Vec::new();
        for (i, p) in params.iter().enumerate() {
            let t = ptypes.get(i).and_then(|x| x.clone());
            if let Some(t) = &t { lc.insert(p.clone(), Some(t.clone())); }
            args.push(t.unwrap_or(TypeExpr::Any));
        }
        let ret = infer_type_of(body, &lc).unwrap_or(TypeExpr::Any);
        return Some(TypeExpr::Fn(args, Box::new(ret)));
    }
    match infer_kind(expr, contracts)? {
        "list" => {
            let elem = infer_elem_kind(expr, contracts).and_then(kind_to_texpr).map(Box::new);
            Some(TypeExpr::List(elem))
        }
        "map" => {
            let kv = infer_map_val_kind(expr, contracts).and_then(kind_to_texpr)
                .map(|vt| (Box::new(TypeExpr::String), Box::new(vt)));
            Some(TypeExpr::Map(kv))
        }
        k => kind_to_texpr(k),
    }
}

#[derive(Clone, PartialEq, Debug)]
enum PathKey {
    Lit(String),
    Node(String),
    Call(String, Vec<PathKey>),
}

fn expr_path_key(e: &Expr) -> Option<PathKey> {
    match e {
        Expr::Str(s) => Some(PathKey::Lit(s.clone())),
        Expr::Ident(n) => Some(PathKey::Node(n.clone())),
        Expr::Call(callee, args) => {
            if let Expr::Ident(f) = &**callee {
                let mut keys = Vec::new();
                for a in args { keys.push(expr_path_key(a)?); }
                Some(PathKey::Call(f.clone(), keys))
            } else { None }
        }
        _ => None,
    }
}

fn describe_path_key(key: &PathKey) -> String {
    match key {
        PathKey::Lit(p) | PathKey::Node(p) => format!("`{p}`"),
        PathKey::Call(f, args) => {
            let parts: Vec<String> = args.iter().map(describe_path_key).collect();
            format!("`{f}({})`", parts.join(", "))
        }
    }
}

/// Is `target` inside (or equal to) directory `root`? Only structural joins are recognized.
fn path_within(root: &PathKey, target: &PathKey) -> bool {
    if root == target { return true; }
    match target {
        PathKey::Call(fname, args) if fname == "join_path" && !args.is_empty() => {
            if &args[0] == root { return true; }
            path_within(root, &args[0])
        }
        _ => false,
    }
}

fn collect_file_effects(expr: &Expr, out: &mut Vec<(&'static str, PathKey)>) {
    if let Expr::Call(callee, args) = expr {
        if let Expr::Ident(name) = &**callee {
            let kind = match name.as_str() {
                "write_file" | "write_json" | "append_file" | "remove_file" | "sqlite_exec" | "sqlite_batch" => Some("write"),
                "read_file" | "read_json" | "sqlite_query" => Some("read"),
                "glob" => Some("dir"),
                _ => None,
            };
            if let Some(k) = kind {
                let key = if k == "dir" {
                    let root_expr = match args.get(1) {
                        Some(Expr::Map(ps)) => ps.iter().find(|(k, _)| k.as_str() == "root").map(|(_, v)| v),
                        _ => None,
                    };
                    match root_expr {
                        Some(e) => expr_path_key(e),
                        None => Some(PathKey::Lit(".".into())),
                    }
                } else {
                    args.first().and_then(expr_path_key)
                };
                if let Some(key) = key { out.push((k, key)); }
            }
        }
    }
    match expr {
        Expr::Call(f, args) => { collect_file_effects(f, out); for a in args { collect_file_effects(a, out); } }
        Expr::List(xs) => for x in xs.iter() { collect_file_effects(x, out); },
        Expr::Map(ps) => for (_, v) in ps { collect_file_effects(v, out); },
        Expr::Index(a, b) => { collect_file_effects(a, out); collect_file_effects(b, out); }
        Expr::Unary(_, e) => collect_file_effects(e, out),
        Expr::Binary(_, a, b) => { collect_file_effects(a, out); collect_file_effects(b, out); }
        Expr::Lambda { body, .. } => collect_file_effects(body, out),
        Expr::When { subject, arms } => {
            collect_file_effects(subject, out);
            for arm in arms {
                if let Some(g) = &arm.guard { collect_file_effects(g, out); }
                collect_file_effects(&arm.body, out);
            }
        }
        _ => {}
    }
}

pub fn first_hole_info(expr: &Expr) -> Option<(&TypeExpr, Option<&str>, Option<&Expr>)> {
    match expr {
        Expr::Hole { contract, hint, must } => Some((contract, hint.as_deref(), must.as_deref())),
        Expr::List(xs) => xs.iter().find_map(first_hole_info),
        Expr::Map(ps) => ps.iter().find_map(|(_, v)| first_hole_info(v)),
        Expr::Call(f, args) => first_hole_info(f).or_else(|| args.iter().find_map(first_hole_info)),
        Expr::Index(a, b) | Expr::Binary(_, a, b) => first_hole_info(a).or_else(|| first_hole_info(b)),
        Expr::Unary(_, e) => first_hole_info(e),
        Expr::Lambda { body, .. } => first_hole_info(body),
        Expr::When { subject, arms } => first_hole_info(subject).or_else(|| arms.iter().find_map(|a| first_hole_info(&a.body))),
        Expr::Let(_, v, b) => first_hole_info(v).or_else(|| first_hole_info(b)),
        _ => None,
    }
}

pub fn hole_must_error(node: &str, hint: Option<&str>) -> AilError {
    let h = hint.map(|h| format!("; hint: {h}")).unwrap_or_default();
    AilError::new("E_CONTRACT", format!("hole for `{node}` violated `must`{h}")).with_node(node)
}


// ---------- runtime ----------
#[derive(Clone, Debug, Default)]
pub struct DebugOpts {
    pub breaks: std::collections::HashSet<String>,
    pub step: bool,
    pub break_on_error: bool,
}

pub struct RunOptions {
    pub holes: HashMap<String, Value>,
    pub hole_meta: HashMap<String, (f64, String)>,
    pub debug: Option<DebugOpts>,
}

/// Interactive plan-graph debugger prompt: reads commands from stdin, prints state.
/// Returns Ok(true) to continue execution, Ok(false) when the user quits.
fn debug_prompt(d: &mut DebugOpts, values: &BTreeMap<String, Value>, layer_nodes: &[String]) -> Result<bool, AilError> {
    use std::io::{BufRead, Write};
    loop {
        eprint!("(ail) ");
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        let n = std::io::stdin().lock().read_line(&mut line).unwrap_or(0);
        if n == 0 {
            eprintln!("[debug] stdin closed — continuing");
            d.step = false;
            return Ok(true);
        }
        let cmd = line.trim();
        let (op, rest) = match cmd.find(char::is_whitespace) {
            Some(i) => (&cmd[..i], cmd[i..].trim()),
            None => (cmd, ""),
        };
        match op {
            "" | "c" | "continue" | "r" | "run" => { d.step = false; return Ok(true); }
            "s" | "step" | "n" | "next" => { d.step = true; return Ok(true); }
            "q" | "quit" | "exit" => return Ok(false),
            "p" | "print" => {
                if rest.is_empty() { eprintln!("[debug] usage: p <node>"); }
                else if let Some(v) = values.get(rest) { println!("{rest} = {}", v.display()); }
                else { eprintln!("[debug] unknown node `{rest}`"); }
            }
            "w" | "where" => {
                for m in layer_nodes {
                    match values.get(m) {
                        Some(v) => println!("{m} = {}", v.display()),
                        None => println!("{m} = <not evaluated>"),
                    }
                }
            }
            "v" | "values" => {
                for (k, v) in values { println!("{k} = {}", v.display()); }
            }
            "b" | "break" => {
                if rest.is_empty() {
                    let mut bs: Vec<String> = d.breaks.iter().cloned().collect();
                    bs.sort();
                    eprintln!("[debug] breaks: {}", if bs.is_empty() { "(none)".to_string() } else { bs.join(", ") });
                } else {
                    d.breaks.insert(rest.to_string());
                    eprintln!("[debug] break at {rest}");
                }
            }
            "d" | "delete" => {
                if d.breaks.remove(rest) { eprintln!("[debug] removed break {rest}"); }
                else { eprintln!("[debug] no break at {rest}"); }
            }
            "h" | "help" | "?" => {
                eprintln!("[debug] commands: (enter)/c continue · s step · n next · p <node> print · w where (current layer) · v values · b <node> break · d <node> delete break · b list breaks · q quit");
            }
            other => eprintln!("[debug] unknown command `{other}` (try h)"),
        }
    }
}

pub struct TraceEntry {
    pub node: String,
    pub deps: Vec<String>,
    pub ms: u128,
    pub contract_ok: Option<bool>,
    pub confidence: Option<f64>,
    pub source: Option<String>,
}

pub struct RunResult {
    pub values: BTreeMap<String, Value>,
    pub trace: Vec<TraceEntry>,
}

fn node_deps(plan: &Plan, names: &HashSet<String>) -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    let mut ffi_defs: Vec<String> = Vec::new();
    for n in &plan.nodes {
        let refs = node_dep_refs(n);
        let mut deps: Vec<String> = refs.iter().filter(|r| names.contains(*r)).cloned().collect();
        let is_ffi_def = refs.contains("ffi_define_structs");
        let uses_ffi_structs = ["ffi_alloc", "ffi_call", "ffi_set", "ffi_get", "ffi_free", "ffi_struct"]
            .iter().any(|b| refs.contains(*b));
        if uses_ffi_structs {
            for df in &ffi_defs {
                if df != &n.name && !deps.contains(df) { deps.push(df.clone()); }
            }
        }
        if is_ffi_def { ffi_defs.push(n.name.clone()); }
        out.insert(n.name.clone(), deps);
    }
    out
}

/// Platform shell: `/bin/sh -c` on Unix, `cmd /C` on Windows.
pub fn shell_command(cmd: &str) -> Command {
    #[cfg(windows)]
    {
        let mut c = Command::new("cmd");
        c.arg("/C").arg(cmd);
        c
    }
    #[cfg(not(windows))]
    {
        let mut c = Command::new("/bin/sh");
        c.arg("-c").arg(cmd);
        c
    }
}

fn int_bound_expr(e: &Expr) -> Option<i64> {
    match e {
        Expr::Int(i) => Some(*i),
        Expr::Unary(op, x) if op == "-" => match &**x { Expr::Int(i) => i.checked_neg(), _ => None },
        _ => None,
    }
}

fn literal_range_args(e: &Expr) -> Option<Vec<Expr>> {
    if let Expr::Call(callee, args) = e {
        if let Expr::Ident(name) = &**callee {
            if name == "range" && (args.len() == 1 || args.len() == 2) && args.iter().all(|a| int_bound_expr(a).is_some()) {
                return Some(args.clone());
            }
        }
    }
    None
}

fn rewrite_range_refs(e: &Expr, ranges: &HashMap<String, Vec<Expr>>, hit: &mut BTreeSet<String>) -> Expr {
    match e {
        Expr::Call(callee, args) => {
            let new_args: Vec<Expr> = args.iter().map(|a| rewrite_range_refs(a, ranges, hit)).collect();
            let mut out_args = new_args;
            if let Expr::Ident(name) = &**callee {
                let hot = matches!(name.as_str(), "map" | "filter" | "fold" | "all" | "any" | "find" | "find_index" | "sum");
                if hot && !out_args.is_empty() {
                    let repl = if let Expr::Ident(first) = &out_args[0] {
                        ranges.get(first).map(|bounds| (first.clone(), bounds.clone()))
                    } else { None };
                    if let Some((first, bounds)) = repl {
                        out_args[0] = Expr::Call(Box::new(Expr::Ident("range".into())), bounds);
                        hit.insert(first);
                    }
                }
            }
            Expr::Call(Box::new((**callee).clone()), out_args)
        }
        Expr::List(xs) => Expr::List(xs.iter().map(|x| rewrite_range_refs(x, ranges, hit)).collect()),
        Expr::Map(ps) => Expr::Map(ps.iter().map(|(k, v)| (k.clone(), rewrite_range_refs(v, ranges, hit))).collect()),
        Expr::Index(a, b) => Expr::Index(Box::new(rewrite_range_refs(a, ranges, hit)), Box::new(rewrite_range_refs(b, ranges, hit))),
        Expr::Unary(op, x) => Expr::Unary(op.clone(), Box::new(rewrite_range_refs(x, ranges, hit))),
        Expr::Binary(op, a, b) => Expr::Binary(op.clone(), Box::new(rewrite_range_refs(a, ranges, hit)), Box::new(rewrite_range_refs(b, ranges, hit))),
        Expr::Lambda { params, ptypes, body } => Expr::Lambda { params: params.clone(), ptypes: ptypes.clone(), body: Box::new(rewrite_range_refs(body, ranges, hit)) },
        Expr::When { subject, arms } => Expr::When {
            subject: Box::new(rewrite_range_refs(subject, ranges, hit)),
            arms: arms.iter().map(|a| crate::ast::Arm {
                pattern: a.pattern.clone(),
                guard: a.guard.as_ref().map(|g| rewrite_range_refs(g, ranges, hit)),
                body: rewrite_range_refs(&a.body, ranges, hit),
            }).collect(),
        },
        Expr::Let(n, v, b) => Expr::Let(n.clone(), Box::new(rewrite_range_refs(v, ranges, hit)), Box::new(rewrite_range_refs(b, ranges, hit))),
        Expr::Hole { contract, hint, must } => Expr::Hole {
            contract: contract.clone(), hint: hint.clone(),
            must: must.as_ref().map(|m| Box::new(rewrite_range_refs(m, ranges, hit))),
        },
        other => other.clone(),
    }
}

/// Optimize away non-escaping `xs = range(<int literals>)` nodes by inlining the range into
/// consuming builtins (fold/map/filter/sum/...), where codegen already has fused direct loops.
pub fn inline_literal_ranges(plan: &Plan) -> Plan {
    let mut ranges: HashMap<String, Vec<Expr>> = HashMap::new();
    for n in &plan.nodes {
        if n.contract.is_none() { if let Some(bounds) = literal_range_args(&n.expr) { ranges.insert(n.name.clone(), bounds); } }
    }
    if ranges.is_empty() { return plan.clone(); }
    let mut hit: BTreeSet<String> = BTreeSet::new();
    let mut new_nodes: Vec<crate::ast::Node> = Vec::with_capacity(plan.nodes.len());
    for n in &plan.nodes {
        if ranges.contains_key(&n.name) {
            new_nodes.push(n.clone());
        } else {
            let mut nn = n.clone();
            nn.expr = rewrite_range_refs(&n.expr, &ranges, &mut hit);
            new_nodes.push(nn);
        }
    }
    if hit.is_empty() { return plan.clone(); }
    let mut still_referenced: BTreeSet<String> = BTreeSet::new();
    for n in &new_nodes {
        for r in node_dep_refs(n) { still_referenced.insert(r); }
    }
    new_nodes.retain(|n| !(ranges.contains_key(&n.name) && hit.contains(&n.name) && !still_referenced.contains(&n.name)));
    Plan { uses: plan.uses.clone(), nodes: new_nodes, types: plan.types.clone() }
}

fn expr_is_pure_arith(e: &Expr, allow_index: bool) -> bool {
    match e {
        Expr::Nil | Expr::Bool(_) | Expr::Int(_) | Expr::Num(_) | Expr::Str(_) | Expr::Ident(_) => true,
        Expr::List(xs) => xs.iter().all(|x| expr_is_pure_arith(x, allow_index)),
        Expr::Map(ps) => ps.iter().all(|(_, v)| expr_is_pure_arith(v, allow_index)),
        Expr::Unary(_, x) => expr_is_pure_arith(x, allow_index),
        Expr::Binary(op, a, b) => {
            if !expr_is_pure_arith(a, allow_index) { return false; }
            match op.as_str() {
                "+" | "-" | "*" => expr_is_pure_arith(b, allow_index),
                "%" => matches!(&**b, Expr::Int(n) if *n != 0) && matches!(&**a, Expr::Ident(_) | Expr::Int(_)),
                _ => false,
            }
        }
        Expr::Index(a, b) => allow_index && expr_is_pure_arith(a, allow_index) && expr_is_pure_arith(b, allow_index),
        _ => false,
    }
}

fn collect_free_occ(expr: &Expr, bound: &mut Vec<String>, out: &mut Vec<String>) {
    match expr {
        Expr::Ident(n) => { if !bound.contains(n) { out.push(n.clone()); } }
        Expr::List(xs) => for x in xs.iter() { collect_free_occ(x, bound, out); },
        Expr::Map(ps) => for (_, v) in ps { collect_free_occ(v, bound, out); },
        Expr::Call(f, args) => { collect_free_occ(f, bound, out); for a in args { collect_free_occ(a, bound, out); } }
        Expr::Index(a, b) => { collect_free_occ(a, bound, out); collect_free_occ(b, bound, out); }
        Expr::Unary(_, e) => collect_free_occ(e, bound, out),
        Expr::Binary(_, a, b) => { collect_free_occ(a, bound, out); collect_free_occ(b, bound, out); }
        Expr::Lambda { params, body, .. } => {
            let added: Vec<String> = params.iter().filter(|p| !bound.contains(p)).cloned().collect();
            for p in &added { bound.push(p.clone()); }
            collect_free_occ(body, bound, out);
            for _ in &added { bound.pop(); }
        }
        Expr::Let(name, val, body) => {
            collect_free_occ(val, bound, out);
            bound.push(name.clone());
            collect_free_occ(body, bound, out);
            bound.pop();
        }
        Expr::When { subject, arms } => {
            collect_free_occ(subject, bound, out);
            for arm in arms {
                let before = bound.len();
                pattern_binds(&arm.pattern, bound);
                if let Some(g) = &arm.guard { collect_free_occ(g, bound, out); }
                collect_free_occ(&arm.body, bound, out);
                bound.truncate(before);
            }
        }
        Expr::Hole { must: Some(m), .. } => collect_free_occ(m, bound, out),
        Expr::Nil | Expr::Bool(_) | Expr::Int(_) | Expr::Num(_) | Expr::Str(_) | Expr::Hole { .. } => {}
    }
}

fn free_var_set(e: &Expr) -> BTreeSet<String> {
    let mut v = Vec::new();
    collect_free_occ(e, &mut Vec::new(), &mut v);
    v.into_iter().collect()
}

fn subst_var(e: &Expr, from: &str, to: &Expr) -> Expr {
    match e {
        Expr::Ident(n) if n == from => to.clone(),
        Expr::Ident(_) | Expr::Nil | Expr::Bool(_) | Expr::Int(_) | Expr::Num(_) | Expr::Str(_) | Expr::Hole { .. } => e.clone(),
        Expr::List(xs) => Expr::List(xs.iter().map(|x| subst_var(x, from, to)).collect()),
        Expr::Map(ps) => Expr::Map(ps.iter().map(|(k, v)| (k.clone(), subst_var(v, from, to))).collect()),
        Expr::Call(f, args) => Expr::Call(Box::new(subst_var(f, from, to)), args.iter().map(|a| subst_var(a, from, to)).collect()),
        Expr::Index(a, b) => Expr::Index(Box::new(subst_var(a, from, to)), Box::new(subst_var(b, from, to))),
        Expr::Unary(op, x) => Expr::Unary(op.clone(), Box::new(subst_var(x, from, to))),
        Expr::Binary(op, a, b) => Expr::Binary(op.clone(), Box::new(subst_var(a, from, to)), Box::new(subst_var(b, from, to))),
        Expr::Lambda { params, ptypes, body } => {
            if params.iter().any(|p| p == from) { e.clone() }
            else { Expr::Lambda { params: params.clone(), ptypes: ptypes.clone(), body: Box::new(subst_var(body, from, to)) } }
        }
        Expr::Let(name, val, body) => {
            let val2 = subst_var(val, from, to);
            if name == from { Expr::Let(name.clone(), Box::new(val2), body.clone()) }
            else { Expr::Let(name.clone(), Box::new(val2), Box::new(subst_var(body, from, to))) }
        }
        Expr::When { subject, arms } => Expr::When {
            subject: Box::new(subst_var(subject, from, to)),
            arms: arms.iter().map(|a| {
                let binds_from = {
                    let mut bs = Vec::new();
                    pattern_binds(&a.pattern, &mut bs);
                    bs.iter().any(|b| b == from)
                };
                if binds_from {
                    crate::ast::Arm { pattern: a.pattern.clone(), guard: a.guard.clone(), body: a.body.clone() }
                } else {
                    crate::ast::Arm {
                        pattern: a.pattern.clone(),
                        guard: a.guard.as_ref().map(|g| subst_var(g, from, to)),
                        body: subst_var(&a.body, from, to),
                    }
                }
            }).collect(),
        },
    }
}

fn simplify_projection(e: &Expr) -> Expr {
    let rec = |x: &Expr| simplify_projection(x);
    match e {
        Expr::List(xs) => Expr::List(xs.iter().map(rec).collect()),
        Expr::Map(ps) => Expr::Map(ps.iter().map(|(k, v)| (k.clone(), rec(v))).collect()),
        Expr::Call(f, args) => Expr::Call(Box::new(rec(f)), args.iter().map(rec).collect()),
        Expr::Unary(op, x) => Expr::Unary(op.clone(), Box::new(rec(x))),
        Expr::Binary(op, a, b) => Expr::Binary(op.clone(), Box::new(rec(a)), Box::new(rec(b))),
        Expr::Lambda { params, ptypes, body } => Expr::Lambda { params: params.clone(), ptypes: ptypes.clone(), body: Box::new(rec(body)) },
        Expr::Let(n, v, b) => Expr::Let(n.clone(), Box::new(rec(v)), Box::new(rec(b))),
        Expr::Index(a, b) => {
            let sa = rec(a); let sb = rec(b);
            match (&sa, &sb) {
                (Expr::List(xs), Expr::Int(k)) => {
                    if *k >= 0 && (*k as usize) < xs.len() { xs[*k as usize].clone() }
                    else { Expr::Index(Box::new(sa), Box::new(sb)) }
                }
                (Expr::Map(ps), Expr::Str(key)) => {
                    if let Some((_, v)) = ps.iter().find(|(k, _)| k.as_str() == key.as_str()) { v.clone() }
                    else { Expr::Index(Box::new(sa), Box::new(sb)) }
                }
                _ => Expr::Index(Box::new(sa), Box::new(sb)),
            }
        }
        _ => e.clone(),
    }
}

fn fuse_fold_map(e: &Expr, counter: &mut usize) -> Expr {
    // recursively transform children first
    let mapped = match e {
        Expr::List(xs) => Expr::List(xs.iter().map(|x| fuse_fold_map(x, counter)).collect()),
        Expr::Map(ps) => Expr::Map(ps.iter().map(|(k, v)| (k.clone(), fuse_fold_map(v, counter))).collect()),
        Expr::Call(f, args) => Expr::Call(Box::new(fuse_fold_map(f, counter)), args.iter().map(|a| fuse_fold_map(a, counter)).collect()),
        Expr::Index(a, b) => Expr::Index(Box::new(fuse_fold_map(a, counter)), Box::new(fuse_fold_map(b, counter))),
        Expr::Unary(op, x) => Expr::Unary(op.clone(), Box::new(fuse_fold_map(x, counter))),
        Expr::Binary(op, a, b) => Expr::Binary(op.clone(), Box::new(fuse_fold_map(a, counter)), Box::new(fuse_fold_map(b, counter))),
        Expr::Lambda { params, ptypes, body } => Expr::Lambda { params: params.clone(), ptypes: ptypes.clone(), body: Box::new(fuse_fold_map(body, counter)) },
        Expr::Let(n, v, b) => Expr::Let(n.clone(), Box::new(fuse_fold_map(v, counter)), Box::new(fuse_fold_map(b, counter))),
        Expr::When { subject, arms } => Expr::When {
            subject: Box::new(fuse_fold_map(subject, counter)),
            arms: arms.iter().map(|a| crate::ast::Arm {
                pattern: a.pattern.clone(),
                guard: a.guard.as_ref().map(|g| fuse_fold_map(g, counter)),
                body: fuse_fold_map(&a.body, counter),
            }).collect(),
        },
        _ => e.clone(),
    };
    if let Expr::Call(callee, args) = &mapped {
        if matches!(&**callee, Expr::Ident(n) if n == "fold") && args.len() == 3 {
            if let Expr::Call(mc, margs) = &args[0] {
                if matches!(&**mc, Expr::Ident(n) if n == "map") && margs.len() == 2 {
                    if let (Expr::Lambda { params: fp, ptypes: fpt, body: fb }, Expr::Lambda { params: gp, ptypes: gpt, body: gb }) = (&margs[1], &args[2]) {
                        if fpt.iter().all(|t| t.is_none()) && gpt.iter().all(|t| t.is_none())
                            && fp.len() == 1 && gp.len() == 2 && expr_is_pure_arith(fb, false) && expr_is_pure_arith(gb, true) {
                            let mut free = free_var_set(fb);
                            for v in free_var_set(gb) { free.insert(v); }
                            let mut fx;
                            let mut fa;
                            loop {
                                *counter += 1;
                                fx = format!("__opt_x_{counter}");
                                fa = format!("__opt_a_{counter}");
                                if !free.contains(&fx) && !free.contains(&fa) { break; }
                            }
                            let fb_ren = subst_var(fb, &fp[0], &Expr::Ident(fx.clone()));
                            let gb_ren = subst_var(gb, &gp[0], &Expr::Ident(fa.clone()));
                            let merged = subst_var(&gb_ren, &gp[1], &fb_ren);
                            let body = simplify_projection(&merged);
                            let new_fold = Expr::Call(callee.clone(), vec![
                                margs[0].clone(),
                                args[1].clone(),
                                Expr::Lambda { params: vec![fa, fx], ptypes: vec![None, None], body: Box::new(body) },
                            ]);
                            return fuse_fold_map(&new_fold, counter);
                        }
                    }
                }
            }
        }
    }
    mapped
}

pub fn optimize_plan(plan: &Plan) -> Plan {
    let ranged = inline_literal_ranges(plan);
    // Find single-use pure map nodes.
    let mut occ: Vec<String> = Vec::new();
    for n in &ranged.nodes { collect_free_occ(&n.expr, &mut Vec::new(), &mut occ); }
    let mut candidate: HashMap<String, Expr> = HashMap::new();
    let mut all_maps: HashMap<String, Expr> = HashMap::new();
    for n in &ranged.nodes {
        if n.contract.is_some() || expr_has_hole(&n.expr) { continue; }
        if let Expr::Call(c, args) = &n.expr {
            if matches!(&**c, Expr::Ident(nm) if nm == "map") && args.len() == 2 {
                if let Expr::Lambda { params, ptypes, body } = &args[1] {
                    if ptypes.iter().all(|t| t.is_none()) && params.len() == 1 && expr_is_pure_arith(body, false) {
                        all_maps.insert(n.name.clone(), n.expr.clone());
                        let count = occ.iter().filter(|x| *x == &n.name).count();
                        if count == 1 { candidate.insert(n.name.clone(), n.expr.clone()); }
                    }
                }
            }
        }
    }
    if candidate.is_empty() && all_maps.is_empty() {
        let mut ctr = 0usize;
        let nodes = ranged.nodes.iter().map(|n| { let mut nn = n.clone(); nn.expr = fuse_fold_map(&n.expr, &mut ctr); nn }).collect();
        return Plan { uses: ranged.uses.clone(), nodes, types: ranged.types.clone() };
    }
    // substitute single-use candidates into other nodes, and inline multi-use map nodes into fold(...) arguments
    let mut new_nodes = Vec::with_capacity(ranged.nodes.len());
    for n in &ranged.nodes {
        let mut nn = n.clone();
        if !candidate.contains_key(&n.name) {
            nn.expr = replace_idents(&n.expr, &candidate);
            if !all_maps.is_empty() {
                nn.expr = inline_map_in_fold(&nn.expr, &all_maps);
            }
        }
        new_nodes.push(nn);
    }
    let mut still: BTreeSet<String> = BTreeSet::new();
    for n in &new_nodes {
        for r in node_dep_refs(n) { still.insert(r); }
    }
    new_nodes.retain(|n| !((candidate.contains_key(&n.name) || all_maps.contains_key(&n.name)) && !still.contains(&n.name)));
    let mut ctr = 0usize;
    for n in new_nodes.iter_mut() { n.expr = fuse_fold_map(&n.expr, &mut ctr); }
    Plan { uses: ranged.uses.clone(), nodes: new_nodes, types: ranged.types.clone() }
}

fn replace_idents(e: &Expr, subs: &HashMap<String, Expr>) -> Expr {
    match e {
        Expr::Ident(n) => subs.get(n).cloned().unwrap_or_else(|| e.clone()),
        Expr::List(xs) => Expr::List(xs.iter().map(|x| replace_idents(x, subs)).collect()),
        Expr::Map(ps) => Expr::Map(ps.iter().map(|(k, v)| (k.clone(), replace_idents(v, subs))).collect()),
        Expr::Call(f, args) => Expr::Call(Box::new(replace_idents(f, subs)), args.iter().map(|a| replace_idents(a, subs)).collect()),
        Expr::Index(a, b) => Expr::Index(Box::new(replace_idents(a, subs)), Box::new(replace_idents(b, subs))),
        Expr::Unary(op, x) => Expr::Unary(op.clone(), Box::new(replace_idents(x, subs))),
        Expr::Binary(op, a, b) => Expr::Binary(op.clone(), Box::new(replace_idents(a, subs)), Box::new(replace_idents(b, subs))),
        Expr::Lambda { params, ptypes, body } => {
            let mut sub2 = subs.clone();
            for p in params { sub2.remove(p); }
            Expr::Lambda { params: params.clone(), ptypes: ptypes.clone(), body: Box::new(replace_idents(body, &sub2)) }
        }
        Expr::Let(name, val, body) => {
            let v2 = replace_idents(val, subs);
            let mut sub2 = subs.clone(); sub2.remove(name);
            Expr::Let(name.clone(), Box::new(v2), Box::new(replace_idents(body, &sub2)))
        }
        Expr::When { subject, arms } => Expr::When {
            subject: Box::new(replace_idents(subject, subs)),
            arms: arms.iter().map(|a| {
                let mut sub2 = subs.clone();
                let mut bs = Vec::new(); pattern_binds(&a.pattern, &mut bs);
                for b in bs { sub2.remove(&b); }
                crate::ast::Arm { pattern: a.pattern.clone(), guard: a.guard.as_ref().map(|g| replace_idents(g, &sub2)), body: replace_idents(&a.body, &sub2) }
            }).collect(),
        },
        _ => e.clone(),
    }
}

fn inline_map_in_fold(e: &Expr, maps: &HashMap<String, Expr>) -> Expr {
    match e {
        Expr::Ident(_) | Expr::Nil | Expr::Bool(_) | Expr::Int(_) | Expr::Num(_) | Expr::Str(_) | Expr::Hole { .. } => e.clone(),
        Expr::List(xs) => Expr::List(xs.iter().map(|x| inline_map_in_fold(x, maps)).collect()),
        Expr::Map(ps) => Expr::Map(ps.iter().map(|(k, v)| (k.clone(), inline_map_in_fold(v, maps))).collect()),
        Expr::Call(f, args) => {
            let is_fold = matches!(&**f, Expr::Ident(n) if n == "fold");
            let new_args: Vec<Expr> = args.iter().enumerate().map(|(i, a)| {
                if is_fold && i == 0 {
                    if let Expr::Ident(n) = a {
                        if let Some(me) = maps.get(n) { return me.clone(); }
                    }
                }
                inline_map_in_fold(a, maps)
            }).collect();
            Expr::Call(Box::new(inline_map_in_fold(f, maps)), new_args)
        }
        Expr::Index(a, b) => Expr::Index(Box::new(inline_map_in_fold(a, maps)), Box::new(inline_map_in_fold(b, maps))),
        Expr::Unary(op, x) => Expr::Unary(op.clone(), Box::new(inline_map_in_fold(x, maps))),
        Expr::Binary(op, a, b) => Expr::Binary(op.clone(), Box::new(inline_map_in_fold(a, maps)), Box::new(inline_map_in_fold(b, maps))),
        Expr::Lambda { params, ptypes, body } => {
            let mut sub = maps.clone();
            for p in params { sub.remove(p); }
            Expr::Lambda { params: params.clone(), ptypes: ptypes.clone(), body: Box::new(inline_map_in_fold(body, &sub)) }
        }
        Expr::Let(name, val, body) => {
            let v2 = inline_map_in_fold(val, maps);
            let mut sub = maps.clone(); sub.remove(name);
            Expr::Let(name.clone(), Box::new(v2), Box::new(inline_map_in_fold(body, &sub)))
        }
        Expr::When { subject, arms } => Expr::When {
            subject: Box::new(inline_map_in_fold(subject, maps)),
            arms: arms.iter().map(|a| {
                let mut sub = maps.clone();
                let mut bs = Vec::new();
                pattern_binds(&a.pattern, &mut bs);
                for b in bs { sub.remove(&b); }
                crate::ast::Arm {
                    pattern: a.pattern.clone(),
                    guard: a.guard.as_ref().map(|g| inline_map_in_fold(g, &sub)),
                    body: inline_map_in_fold(&a.body, &sub),
                }
            }).collect(),
        },
    }
}

/// Strongly connected components among lambda nodes: nodes that reference each other (and are all
/// lambdas) form a mutually recursive group evaluated together. Returns member -> sorted members.
pub fn lambda_groups(plan: &Plan) -> HashMap<String, Vec<String>> {
    let lams: BTreeMap<String, &Node> = plan.nodes.iter()
        .filter(|n| matches!(n.expr, Expr::Lambda { .. }))
        .map(|n| (n.name.clone(), n))
        .collect();
    if lams.len() < 2 { return HashMap::new(); }
    let names: Vec<String> = lams.keys().cloned().collect();
    let idx: HashMap<&str, usize> = names.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); names.len()];
    let mut radj: Vec<Vec<usize>> = vec![Vec::new(); names.len()];
    for (i, n) in names.iter().enumerate() {
        let node = lams[n];
        let mut refs = BTreeSet::new();
        if let Expr::Lambda { params, body, .. } = &node.expr {
            collect_refs(body, &mut params.clone(), &mut refs);
        }
        for r in refs {
            if let Some(&j) = idx.get(r.as_str()) {
                adj[i].push(j);
                radj[j].push(i);
            }
        }
    }
    let reach = |start: usize, graph: &Vec<Vec<usize>>| -> BTreeSet<usize> {
        let mut seen = BTreeSet::new();
        let mut stack = vec![start];
        while let Some(x) = stack.pop() {
            for &y in &graph[x] {
                if seen.insert(y) { stack.push(y); }
            }
        }
        seen
    };
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    let mut assigned: BTreeSet<usize> = BTreeSet::new();
    for i in 0..names.len() {
        if assigned.contains(&i) { continue; }
        let fwd = reach(i, &adj);
        let bwd = reach(i, &radj);
        let mut grp: Vec<usize> = fwd.intersection(&bwd).cloned().collect();
        grp.push(i);
        grp.sort();
        grp.dedup();
        if grp.len() >= 2 {
            let ms: Vec<String> = grp.iter().map(|k| names[*k].clone()).collect();
            for k in &grp { assigned.insert(*k); out.insert(names[*k].clone(), ms.clone()); }
        } else {
            assigned.insert(i);
        }
    }
    out
}

/// Evaluate a mutually recursive group of lambda nodes: every member sees the whole group.
pub fn eval_lambda_group(nodes: &[Node], globals: &Arc<BTreeMap<String, Value>>, _holes: &HashMap<String, Value>) -> Result<Vec<(String, Value)>, AilError> {
    let names: Vec<String> = nodes.iter().map(|n| n.name.clone()).collect();
    let cell: Arc<std::sync::OnceLock<Vec<(String, Arc<crate::value::Lambda>)>>> = Arc::new(std::sync::OnceLock::new());
    let mut lams: Vec<(String, Arc<crate::value::Lambda>)> = Vec::new();
    for n in nodes {
        let (params, ptypes, body) = match &n.expr {
            Expr::Lambda { params, ptypes, body } => (params, ptypes, body),
            _ => return Err(AilError::new("E_CYCLE", format!("node `{}` is not a lambda and cannot join a mutually recursive group", n.name)).with_node(&n.name).with_line(n.line)),
        };
        let mut refs = BTreeSet::new();
        collect_refs(body, &mut params.clone(), &mut refs);
        let self_name = if refs.contains(&n.name) { Some(n.name.clone()) } else { None };
        let proto = compile_lambda(params, &[], body, globals, self_name.as_deref(), &names).map(Arc::new);
        lams.push((n.name.clone(), Arc::new(crate::value::Lambda {
            params: params.clone(),
            ptypes: ptypes.clone(),
            body: (**body).clone(),
            globals: Arc::clone(globals),
            locals: Vec::new(),
            proto,
            self_name,
            group: Some(Arc::clone(&cell)),
        })));
    }
    let _ = cell.set(lams.clone());
    Ok(lams.into_iter().map(|(n, l)| (n, Value::Lambda(l))).collect())
}

pub fn run_plan(plan: &Plan, opts: &RunOptions) -> Result<RunResult, AilError> {
    let errors = static_check(plan);
    if let Some(e) = errors.into_iter().next() { return Err(e); }
    let effective_plan = optimize_plan(plan);
    let plan = &effective_plan;

    let by_name: Arc<HashMap<String, Node>> = Arc::new(plan.nodes.iter().map(|n| (n.name.clone(), n.clone())).collect());
    let names: HashSet<String> = by_name.keys().cloned().collect();
    let deps = node_deps(plan, &names);
    let holes = Arc::new(opts.holes.clone());

    let groups = lambda_groups(plan);
    // Units: a single node, or a mutually recursive lambda group evaluated together.
    let mut units: Vec<Vec<String>> = Vec::new();
    let mut unit_of: HashMap<String, String> = HashMap::new();
    {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for n in &plan.nodes {
            if seen.contains(&n.name) { continue; }
            let members = groups.get(&n.name).cloned().unwrap_or_else(|| vec![n.name.clone()]);
            let key = members.join("\u{1}");
            for m in &members { seen.insert(m.clone()); unit_of.insert(m.clone(), key.clone()); }
            units.push(members);
        }
    }
    let unit_members: BTreeMap<String, Vec<String>> = units.iter().map(|ms| (ms.join("\u{1}"), ms.clone())).collect();
    let unit_deps: HashMap<String, BTreeSet<String>> = units.iter().map(|ms| {
        let mut d: BTreeSet<String> = BTreeSet::new();
        for m in ms {
            for dep in &deps[m] {
                if dep == m {
                    // non-lambda self reference: keep the self dependency so it stays an E_CYCLE
                    if let Some(u) = unit_of.get(dep) { d.insert(u.clone()); }
                } else if !ms.contains(dep) {
                    if let Some(u) = unit_of.get(dep) { d.insert(u.clone()); }
                }
            }
        }
        (ms.join("\u{1}"), d)
    }).collect();

    let mut remaining: BTreeSet<String> = unit_members.keys().cloned().collect();
    let mut done_units: BTreeSet<String> = BTreeSet::new();
    let mut values: BTreeMap<String, Value> = BTreeMap::new();
    let mut trace: Vec<TraceEntry> = Vec::new();
    let mut dbg: Option<DebugOpts> = opts.debug.clone();
    let mut layer_no: usize = 0;

    while !remaining.is_empty() {
        let layer: Vec<String> = remaining.iter()
            .filter(|u| unit_deps[u.as_str()].iter().all(|d| done_units.contains(d)))
            .cloned().collect();
        if layer.is_empty() {
            return Err(AilError::new("E_CYCLE", "dependency cycle detected in plan (a mutually recursive cycle may only contain lambda nodes)"));
        }
        let base = Arc::new(values.clone());
        type Rows = Vec<(String, Value, u128, Option<bool>)>;
        let mut jobs: Vec<Box<dyn FnOnce() -> Result<Rows, (String, AilError)> + Send + 'static>> = Vec::with_capacity(layer.len());
        for ukey in &layer {
            let nodes: Vec<Node> = unit_members[ukey].iter().map(|m| by_name[m].clone()).collect();
            let base = Arc::clone(&base);
            let holes = Arc::clone(&holes);
            let by_name = Arc::clone(&by_name);
            jobs.push(Box::new(move || -> Result<Rows, (String, AilError)> {
                let t0 = Instant::now();
                let first = nodes[0].name.clone();
                let raw: Vec<(String, Value)> = if nodes.len() == 1 {
                    let node = &nodes[0];
                    match eval_expr_top(&node.expr, &base, &[], &node.name, &holes).map_err(|e| e.with_line(node.line)) {
                        Ok(v) => vec![(node.name.clone(), v)],
                        Err(e) => return Err((first, e)),
                    }
                } else {
                    match eval_lambda_group(&nodes, &base, &holes) {
                        Ok(vs) => vs,
                        Err(e) => return Err((first, e)),
                    }
                };
                let ms = t0.elapsed().as_millis();
                let mut rows: Rows = Vec::new();
                for (name, v) in raw {
                    let node = &by_name[&name];
                    let contract_ok = if let Some(c) = &node.contract {
                        if !c.matches(&v) {
                            return Err((name.clone(), AilError::new(
                                "E_CONTRACT",
                                format!("node `{}` violates contract {} (got {})", node.name, c.show(), v.display()),
                            ).with_node(&name).with_line(node.line)));
                        }
                        Some(true)
                    } else { None };
                    rows.push((name, v, ms, contract_ok));
                }
                Ok(rows)
            }));
        }
        let results: Vec<Result<Rows, (String, AilError)>> = par::run(jobs).into_iter()
            .enumerate()
            .map(|(i, r)| r.unwrap_or_else(|| Err((layer.get(i).cloned().unwrap_or_default(), AilError::new("E_RUNTIME", "parallel layer worker panicked")))))
            .collect();
        for r in results {
            match r {
                Ok(rows) => {
                    for (name, v, ms, contract_ok) in rows {
                        let (confidence, source) = match opts.hole_meta.get(&name) {
                            Some((c, s)) => (Some(*c), Some(s.clone())),
                            None => (None, None),
                        };
                        trace.push(TraceEntry { node: name.clone(), deps: deps[&name].clone(), ms, contract_ok, confidence, source });
                        values.insert(name.clone(), v);
                    }
                }
                Err((failed_node, e)) => {
                    let mut seen = std::collections::BTreeSet::new();
                    let mut stack: Vec<String> = deps.get(&failed_node).cloned().unwrap_or_default();
                    while let Some(d) = stack.pop() {
                        if seen.insert(d.clone()) {
                            if let Some(ds) = deps.get(&d) { for x in ds { stack.push(x.clone()); } }
                        }
                    }
                    let e = e.with_deps(seen.into_iter().collect());
                    if let Some(d) = dbg.as_mut() {
                        if d.break_on_error {
                            eprintln!("[debug] error in `{failed_node}`: {}", e.to_json());
                            match debug_prompt(d, &values, &[]) {
                                Ok(true) => {}
                                Ok(false) => return Err(AilError::new("E_DEBUG", "debugger quit")),
                                Err(_) => {}
                            }
                        }
                    }
                    return Err(e);
                }
            }
        }
        layer_no += 1;
        if let Some(d) = dbg.as_mut() {
            let layer_nodes: Vec<String> = layer.iter().flat_map(|u| unit_members[u].iter().cloned()).collect();
            let hit_break = layer_nodes.iter().any(|m| d.breaks.contains(m));
            if d.step || hit_break {
                for m in &layer_nodes {
                    let mark = if d.breaks.contains(m) { "* " } else { "" };
                    eprintln!("[debug] layer {layer_no}: {mark}{m} = {}", values[m].display());
                }
                match debug_prompt(d, &values, &layer_nodes) {
                    Ok(true) => {}
                    Ok(false) => return Err(AilError::new("E_DEBUG", "debugger quit")),
                    Err(e) => return Err(e),
                }
            }
        }
        for ukey in &layer {
            done_units.insert(ukey.clone());
            remaining.remove(ukey);
        }
    }
    Ok(RunResult { values, trace })
}

// ---------- expression evaluation ----------
fn err(code: &'static str, msg: impl Into<String>, node: &str) -> AilError {
    AilError::new(code, msg).with_node(node)
}

fn lookup<'a>(name: &str, globals: &'a Arc<BTreeMap<String, Value>>, locals: &'a [(&'a str, Value)]) -> Option<&'a Value> {
    for (k, v) in locals.iter().rev() {
        if *k == name { return Some(v); }
    }
    globals.get(name)
}

fn call_lambda(l: &Arc<crate::value::Lambda>, args: &[Value], node: &str, holes: &HashMap<String, Value>) -> Result<Value, AilError> {
    let _depth = DepthGuard::enter(node)?;
    if args.len() != l.params.len() {
        return Err(err("E_ARITY", format!("lambda expects {} args, got {}", l.params.len(), args.len()), node));
    }
    for (i, pt) in l.ptypes.iter().enumerate() {
        if let Some(t) = pt {
            if let (Some(p), Some(v)) = (l.params.get(i), args.get(i)) {
                if !t.matches(v) {
                    return Err(err("E_TYPE", format!("lambda parameter `{p}` expects {} (got {})", t.show(), v.display()), node));
                }
            }
        }
    }
    if let Some(proto) = &l.proto {
        return run_proto(proto, l, args, node, holes).map_err(|mut e| {
            let fname = l.self_name.as_deref().unwrap_or("<lambda>");
            e.push_frame(format!("{fname} @ {node}"));
            e
        });
    }
    let mut frame: Vec<(&str, Value)> = l.locals.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    if let Some(sn) = &l.self_name {
        frame.push((sn.as_str(), Value::Lambda(Arc::clone(l))));
    }
    if let Some(g) = &l.group {
        if let Some(ms) = g.get() {
            for (nm, m) in ms.iter() { frame.push((nm.as_str(), Value::Lambda(Arc::clone(m)))); }
        }
    }
    for (p, v) in l.params.iter().zip(args.iter()) {
        frame.push((p.as_str(), v.clone()));
    }
    eval_expr(&l.body, &l.globals, &frame, node, holes).map_err(|mut e| {
        let fname = l.self_name.as_deref().unwrap_or("<lambda>");
        e.push_frame(format!("{fname} @ {node}"));
        e
    })
}

pub fn eval_expr<'a>(expr: &Expr, globals: &Arc<BTreeMap<String, Value>>, locals: &[(&'a str, Value)], node: &str, holes: &HashMap<String, Value>) -> Result<Value, AilError> {
    eval_expr_impl(expr, globals, locals, node, holes, false)
}

/// Evaluate a node's top-level expression (allows a recursive lambda node to bind its own name).
pub fn eval_expr_top<'a>(expr: &Expr, globals: &Arc<BTreeMap<String, Value>>, locals: &[(&'a str, Value)], node: &str, holes: &HashMap<String, Value>) -> Result<Value, AilError> {
    eval_expr_impl(expr, globals, locals, node, holes, true)
}

fn eval_expr_impl<'a>(expr: &Expr, globals: &Arc<BTreeMap<String, Value>>, locals: &[(&'a str, Value)], node: &str, holes: &HashMap<String, Value>, top: bool) -> Result<Value, AilError> {
    match expr {
        Expr::Nil => Ok(Value::Nil),
        Expr::Bool(b) => Ok(Value::Bool(*b)),
        Expr::Int(i) => Ok(Value::Int(*i)),
        Expr::Num(n) => Ok(Value::Num(*n)),
        Expr::Str(s) => Ok(Value::str(s.clone())),
        Expr::Ident(name) => {
            if let Some(v) = lookup(name, globals, locals) { return Ok(v.clone()); }
            if is_builtin(name) { return Ok(Value::builtin(name.clone())); }
            Err(err("E_UNBOUND", format!("unbound name: {name}"), node))
        }
        Expr::List(items) => {
            match items.len() {
                1 => Ok(Value::list1(eval_expr(&items[0], globals, locals, node, holes)?)),
                2 => Ok(Value::list2(eval_expr(&items[0], globals, locals, node, holes)?, eval_expr(&items[1], globals, locals, node, holes)?)),
                3 => Ok(Value::list3(eval_expr(&items[0], globals, locals, node, holes)?, eval_expr(&items[1], globals, locals, node, holes)?, eval_expr(&items[2], globals, locals, node, holes)?)),
                4 => Ok(Value::list4(eval_expr(&items[0], globals, locals, node, holes)?, eval_expr(&items[1], globals, locals, node, holes)?, eval_expr(&items[2], globals, locals, node, holes)?, eval_expr(&items[3], globals, locals, node, holes)?)),
                _ => {
                    let mut xs = Vec::with_capacity(items.len());
                    for it in items { xs.push(eval_expr(it, globals, locals, node, holes)?); }
                    Ok(Value::list(xs))
                }
            }
        }
        Expr::Map(pairs) => {
            match pairs.len() {
                1 => {
                    let (k, v) = &pairs[0];
                    Ok(Value::record1((k.clone(), eval_expr(v, globals, locals, node, holes)?)))
                }
                2 => {
                    let (k0, v0) = &pairs[0]; let (k1, v1) = &pairs[1];
                    Ok(Value::record2((k0.clone(), eval_expr(v0, globals, locals, node, holes)?), (k1.clone(), eval_expr(v1, globals, locals, node, holes)?)))
                }
                3 => {
                    let (k0, v0) = &pairs[0]; let (k1, v1) = &pairs[1]; let (k2, v2) = &pairs[2];
                    Ok(Value::record3((k0.clone(), eval_expr(v0, globals, locals, node, holes)?), (k1.clone(), eval_expr(v1, globals, locals, node, holes)?), (k2.clone(), eval_expr(v2, globals, locals, node, holes)?)))
                }
                4 => {
                    let (k0, v0) = &pairs[0]; let (k1, v1) = &pairs[1]; let (k2, v2) = &pairs[2]; let (k3, v3) = &pairs[3];
                    Ok(Value::record4((k0.clone(), eval_expr(v0, globals, locals, node, holes)?), (k1.clone(), eval_expr(v1, globals, locals, node, holes)?), (k2.clone(), eval_expr(v2, globals, locals, node, holes)?), (k3.clone(), eval_expr(v3, globals, locals, node, holes)?)))
                }
                _ => {
                    let mut entries = Vec::with_capacity(pairs.len());
                    for (k, v) in pairs { entries.push((k.clone(), eval_expr(v, globals, locals, node, holes)?)); }
                    Ok(Value::record(entries))
                }
            }
        }
        Expr::Let(name, val, body) => {
            let v = eval_expr_impl(val, globals, locals, node, holes, false)?;
            let mut frame: Vec<(&str, Value)> = locals.to_vec();
            frame.push((name.as_str(), v));
            eval_expr_impl(body, globals, &frame, node, holes, false)
        }
        Expr::Lambda { params, ptypes, body } => {
            let mut self_name: Option<String> = None;
            if top {
                // The node binding itself names the function; recursion also resolves through it.
                self_name = Some(node.to_string());
            }
            let proto = compile_lambda(params, locals, body, globals, self_name.as_deref(), &[]).map(Arc::new);
            Ok(Value::Lambda(Arc::new(crate::value::Lambda {
                params: params.clone(),
                ptypes: ptypes.clone(),
                body: (**body).clone(),
                globals: Arc::clone(globals),
                locals: locals.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
                proto,
                self_name,
                group: None,
            })))
        }
        Expr::Hole { contract, hint, must } => match holes.get(node) {
            Some(v) => {
                if !contract.matches(v) {
                    let h = hint.as_ref().map(|h| format!("; hint: {h}")).unwrap_or_default();
                    return Err(err("E_CONTRACT", format!("hole for `{node}` violates {} (got {}){h}", contract.show(), v.display()), node));
                }
                if let Some(m) = must {
                    let mut frame: Vec<(&str, Value)> = locals.to_vec();
                    frame.push((node, v.clone()));
                    let ok = eval_expr_impl(m, globals, &frame, node, holes, false)?;
                    if !ok.truthy() { return Err(hole_must_error(node, hint.as_deref())); }
                }
                Ok(v.clone())
            }
            None => {
                let h = hint.as_ref().map(|h| format!("; hint: {h}")).unwrap_or_default();
                Err(err("E_HOLE", format!("unresolved hole in node `{node}` (contract {}){h}", contract.show()), node))
            }
        },
        Expr::Index(a, b) => {
            let av = eval_expr(a, globals, locals, node, holes)?;
            let bv = eval_expr(b, globals, locals, node, holes)?;
            index_value(av, bv, node)
        }
        Expr::Unary(op, e) => {
            let v = eval_expr(e, globals, locals, node, holes)?;
            unary_value(op, v, node)
        }
        Expr::Binary(op, a, b) => {
            if op == "&&" {
                let l = eval_expr(a, globals, locals, node, holes)?;
                if !l.truthy() { return Ok(Value::Bool(false)); }
                return Ok(Value::Bool(eval_expr(b, globals, locals, node, holes)?.truthy()));
            }
            if op == "||" {
                let l = eval_expr(a, globals, locals, node, holes)?;
                if l.truthy() { return Ok(Value::Bool(true)); }
                return Ok(Value::Bool(eval_expr(b, globals, locals, node, holes)?.truthy()));
            }
            let l = eval_expr(a, globals, locals, node, holes)?;
            let r = eval_expr(b, globals, locals, node, holes)?;
            eval_binary(op, l, r, node)
        }
        Expr::When { subject, arms } => {
            let sv = eval_expr(subject, globals, locals, node, holes)?;
            for arm in arms {
                // Test the pattern before touching `locals`: failed literal arms stay allocation-free.
                let binds: Option<BTreeMap<String, Value>> = match &arm.pattern {
                    Pattern::Wild => None,
                    Pattern::Bind(_, None) => None,
                    Pattern::Nil | Pattern::Bool(_) | Pattern::Num(_) | Pattern::Str(_) => {
                        let ok = match &arm.pattern {
                            Pattern::Nil => sv.is_nil(),
                            Pattern::Bool(b) => sv.as_bool() == Some(*b),
                            Pattern::Num(n) => if let Some(i) = sv.as_int() { (i as f64) == *n } else { sv.as_num().map(|x| x == *n).unwrap_or(false) },
                            Pattern::Str(st) => sv.as_str_ref().map(|x| x == st.as_str()).unwrap_or(false),
                            _ => unreachable!(),
                        };
                        if !ok { continue; }
                        None
                    }
                    pat => match try_match(pat, &sv) {
                        Some(b) => Some(b),
                        None => continue,
                    },
                };
                let mut frame: Vec<(&str, Value)> = locals.to_vec();
                match (&arm.pattern, &binds) {
                    (Pattern::Bind(name, None), None) => frame.push((name.as_str(), sv.clone())),
                    (_, Some(b)) => for (k, v) in b.iter() { frame.push((k.as_str(), v.clone())); },
                    _ => {}
                }
                if let Some(g) = &arm.guard {
                    if !eval_expr(g, globals, &frame, node, holes)?.truthy() { continue; }
                }
                return eval_expr(&arm.body, globals, &frame, node, holes);
            }
            Err(err("E_MATCH", format!("no pattern arm matched value {}", sv.display()), node))
        }
        Expr::Call(callee, args) => {
            if let Expr::Ident(fname) = &**callee {
                if let Some(res) = try_fast_range_call(fname, args, globals, locals, node, holes) { return res; }
            }
            let f = eval_expr(callee, globals, locals, node, holes)?;
            let mut vals = Vec::with_capacity(args.len());
            for a in args { vals.push(eval_expr(a, globals, locals, node, holes)?); }
            {
    let __v = f;
    '__m: {
        if let Some(l) = __v.as_lambda() { break '__m call_lambda(&l, &vals, node, holes); }
        if let Some(f) = __v.as_native() { break '__m native_call(&f, &vals, node); }
        if let Some(name) = __v.as_builtin() { break '__m call_builtin(name.as_str(), vals, node, holes); }
        { let other = __v; break '__m Err(err("E_RUNTIME", format!("{} is not callable", other.display()), node)); }
    }
}
        }
    }
}

fn as_num(v: &Value, node: &str) -> Result<f64, AilError> {
    {
    let __v = v;
    '__m: {
        if let Some(i) = __v.as_int() { break '__m Ok(i as f64); }
        if let Some(n) = __v.as_num() { break '__m Ok(n); }
        { let other = __v; break '__m Err(err("E_TYPE", format!("number expected, got {}", other.type_name()), node)); }
    }
}
}

fn as_i64(v: &Value) -> Option<i64> {
    {
    let __v = v;
    '__m: {
        if let Some(i) = __v.as_int() { break '__m Some(i); }
        if let Some(n) = __v.as_num() { if n.fract() == 0.0 && n.is_finite() && n >= -9.22e18 && n <= 9.22e18 { break '__m Some(n as i64); } }
        break '__m None;
    }
}
}

fn int_or_num(i: i128) -> Value {
    if i >= i64::MIN as i128 && i <= i64::MAX as i128 { Value::Int(i as i64) } else { Value::Num(i as f64) }
}

fn eval_binary(op: &str, l: Value, r: Value, node: &str) -> Result<Value, AilError> {
    match op {
        "+" => {
            if let (Some(a), Some(b)) = (l.as_int(), r.as_int()) { return Ok(int_or_num(a as i128 + b as i128)); }
            if let (Some(a), Some(b)) = (l.as_str_ref(), r.as_str_ref()) { return Ok(Value::str(format!("{a}{b}"))); }
            let is_num_l = l.as_int().is_some() || l.as_num().is_some();
            let is_num_r = r.as_int().is_some() || r.as_num().is_some();
            if is_num_l && is_num_r { return Ok(Value::Num(as_num(&l, node)? + as_num(&r, node)?)); }
            Err(err("E_TYPE", format!("cannot add {} and {}", l.type_name(), r.type_name()), node))
        }
        "-" | "*" => {
            if let (Some(a), Some(b)) = (l.as_int(), r.as_int()) {
                let v = if op == "-" { a.checked_sub(b) } else { a.checked_mul(b) };
                return Ok(match v { Some(x) => Value::Int(x), None => Value::Num(if op == "-" { a as f64 - b as f64 } else { a as f64 * b as f64 }) });
            }
            let a = as_num(&l, node)?; let b = as_num(&r, node)?;
            Ok(Value::Num(if op == "-" { a - b } else { a * b }))
        }
        "/" => {
            if let (Some(a), Some(b)) = (l.as_int(), r.as_int()) {
                if b == 0 { return Err(err("E_TYPE", "division by zero", node)); }
                return if a % b == 0 { Ok(Value::Int(a / b)) } else { Ok(Value::Num(a as f64 / b as f64)) };
            }
            let a = as_num(&l, node)?;
            let b = as_num(&r, node)?;
            if b == 0.0 { return Err(err("E_TYPE", "division by zero", node)); }
            Ok(Value::Num(a / b))
        }
        "%" => {
            if let (Some(a), Some(b)) = (l.as_int(), r.as_int()) {
                if b == 0 { return Err(err("E_TYPE", "division by zero", node)); }
                return Ok(Value::Int(a % b));
            }
            let a = as_num(&l, node)?;
            let b = as_num(&r, node)?;
            if b == 0.0 { return Err(err("E_TYPE", "division by zero", node)); }
            Ok(Value::Num(a % b))
        }
        "==" => Ok(Value::Bool(values_equal(&l, &r))),
        "!=" => Ok(Value::Bool(!values_equal(&l, &r))),
        "<" | "<=" | ">" | ">=" => {
            let cmp_num = |a: f64, b: f64| match op { "<" => a < b, "<=" => a <= b, ">" => a > b, _ => a >= b };
            if let (Some(a), Some(b)) = (l.as_int(), r.as_int()) { return Ok(Value::Bool(cmp_num(a as f64, b as f64))); }
            if let (Some(a), Some(b)) = (l.as_str_ref(), r.as_str_ref()) {
                let res = match op { "<" => a < b, "<=" => a <= b, ">" => a > b, _ => a >= b };
                return Ok(Value::Bool(res));
            }
            let is_num_l = l.as_int().is_some() || l.as_num().is_some();
            let is_num_r = r.as_int().is_some() || r.as_num().is_some();
            if is_num_l && is_num_r {
                let a = as_num(&l, node)?; let b = as_num(&r, node)?;
                return Ok(Value::Bool(cmp_num(a, b)));
            }
            Err(err("E_TYPE", format!("cannot compare {} and {}", l.type_name(), r.type_name()), node))
        }
        other => Err(err("E_RUNTIME", format!("unknown operator: {other}"), node)),
    }
}

fn cmp_values(a: &Value, b: &Value, node: &str) -> Result<std::cmp::Ordering, AilError> {
    if let (Some(x), Some(y)) = (a.as_int(), b.as_int()) { return Ok(x.cmp(&y)); }
    if let (Some(x), Some(y)) = (a.as_str_ref(), b.as_str_ref()) { return Ok(x.cmp(y)); }
    let is_num_a = a.as_int().is_some() || a.as_num().is_some();
    let is_num_b = b.as_int().is_some() || b.as_num().is_some();
    if is_num_a && is_num_b {
        let x = as_num(a, node)?; let y = as_num(b, node)?;
        return Ok(x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal));
    }
    Err(err("E_TYPE", format!("cannot compare {} and {}", a.type_name(), b.type_name()), node))
}

fn validate_value(v: &Value, schema: &Value, path: &str, errs: &mut Vec<String>) {
    let type_ok = |want: &str, v: &Value| -> bool {
        match want {
            "any" => true,
            "string" => v.as_str_ref().is_some(),
            "bytes" => v.as_bytes_ref().is_some(),
            "buffer" => v.as_buf_ref().is_some(),
            "number" => v.as_int().is_some() || v.as_num().is_some(),
            "bool" => v.as_bool().is_some(),
            "nil" => v.is_nil(),
            "list" => v.is_list(),
            "map" => v.as_map_ref().is_some(),
            _ => false,
        }
    };
    if let Some(t0) = schema.as_str_ref() {
        if t0 == "any" { return; }
        if !matches!(t0, "string" | "bytes" | "number" | "bool" | "nil" | "list" | "map") {
            errs.push(format!("{path}: unknown schema type `{t0}`"));
        } else if !type_ok(t0, v) {
            errs.push(format!("{path}: expected {t0}, got {} ({})", v.type_name(), v.display()));
        }
        return;
    }
    if let Some(sm) = schema.as_map_ref() {
        if let Some(tv) = sm.get("type") {
            let t = match tv.as_str_ref() {
                Some(s) => s.to_string(),
                None => { errs.push(format!("{path}: schema type must be a string, got {}", tv.type_name())); return; }
            };
            if !matches!(t.as_str(), "string" | "bytes" | "number" | "bool" | "nil" | "list" | "map" | "any") {
                errs.push(format!("{path}: unknown schema type `{t}`"));
                return;
            }
            if !type_ok(&t, v) {
                errs.push(format!("{path}: expected {t}, got {} ({})", v.type_name(), v.display()));
                return;
            }
            if t.as_str() == "list" {
                if let Some(item_schema) = sm.get("items") {
                    if let Some(xs) = v.as_list_ref() {
                        for (i, x) in xs.iter().enumerate() { validate_value(x, item_schema, &format!("{path}[{i}]"), errs); }
                    } else if let Some(xs) = v.as_ints_ref() {
                        for (i, x) in xs.iter().enumerate() { validate_value(&Value::Int(*x), item_schema, &format!("{path}[{i}]"), errs); }
                    } else if let Some(xs) = v.as_strs_ref() {
                        for (i, x) in xs.iter().enumerate() { validate_value(&Value::str(x), item_schema, &format!("{path}[{i}]"), errs); }
                    } else if let Some(xs) = v.as_floats_ref() {
                        for (i, x) in xs.iter().enumerate() { validate_value(&Value::Num(*x), item_schema, &format!("{path}[{i}]"), errs); }
                    } else if let Some(r) = v.as_recs_ref() {
                        let n = r.ncols;
                        for i in 0..r.nrows() {
                            let row = Value::recs_row_value(&r.keys, &r.flat[i * n..i * n + n]);
                            validate_value(&row, item_schema, &format!("{path}[{i}]"), errs);
                        }
                    } else if let Some(mx) = v.as_matrix_ref() {
                        for i in 0..mx.nrows() { validate_value(&mx.row_value(i), item_schema, &format!("{path}[{i}]"), errs); }
                    }
                }
            } else if t.as_str() == "map" {
                if let Some(val_schema) = sm.get("values") {
                    if let Some(m) = v.as_map_ref() {
                        for (k, x) in m.iter() { validate_value(x, val_schema, &format!("{path}.{k}"), errs); }
                    }
                }
            }
        } else if let Some(m) = v.as_map_ref() {
            for (k, fs) in sm.iter() {
                match m.get(k) {
                    Some(x) => validate_value(x, fs, &format!("{path}.{k}"), errs),
                    None => errs.push(format!("{path}.{k}: missing required key")),
                }
            }
        } else {
            errs.push(format!("{path}: expected map, got {} ({})", v.type_name(), v.display()));
        }
        return;
    }
    errs.push(format!("{path}: schema must be a string or map, got {}", schema.type_name()));
}

fn values_equal(a: &Value, b: &Value) -> bool {
    if a.is_nil() || b.is_nil() { return a.is_nil() && b.is_nil(); }
    if let (Some(x), Some(y)) = (a.as_bool(), b.as_bool()) { return x == y; }
    if let (Some(x), Some(y)) = (a.as_int(), b.as_int()) { return x == y; }
    if let (Some(x), Some(y)) = (a.as_num(), b.as_num()) { return x == y; }
    if let (Some(x), Some(y)) = (a.as_int(), b.as_num()) { return x as f64 == y; }
    if let (Some(y), Some(x)) = (b.as_int(), a.as_num()) { return x == y as f64; }
    if let (Some(x), Some(y)) = (a.as_str_ref(), b.as_str_ref()) { return x == y; }
    if let (Some(x), Some(y)) = (a.as_list_ref(), b.as_list_ref()) {
        return x.len() == y.len() && x.iter().zip(y.iter()).all(|(a, b)| values_equal(a, b));
    }
    if let (Some(x), Some(y)) = (a.as_ints_ref(), b.as_ints_ref()) { return x.as_slice() == y.as_slice(); }
    if let (Some(x), Some(y)) = (a.as_ints_ref(), b.as_list_ref()) {
        return x.len() == y.len() && x.iter().zip(y.iter()).all(|(i, v)| values_equal(&Value::Int(*i), v));
    }
    if let (Some(x), Some(y)) = (b.as_ints_ref(), a.as_list_ref()) {
        return x.len() == y.len() && x.iter().zip(y.iter()).all(|(i, v)| values_equal(&Value::Int(*i), v));
    }
    if let (Some(x), Some(y)) = (a.as_strs_ref(), b.as_strs_ref()) {
        return x.len() == y.len() && x.iter().zip(y.iter()).all(|(a, b)| a == b);
    }
    if let (Some(x), Some(y)) = (a.as_strs_ref(), b.as_list_ref()) {
        return x.len() == y.len() && x.iter().zip(y.iter()).all(|(s, v)| values_equal(&Value::str(s), v));
    }
    if let (Some(x), Some(y)) = (b.as_strs_ref(), a.as_list_ref()) {
        return x.len() == y.len() && x.iter().zip(y.iter()).all(|(s, v)| values_equal(&Value::str(s), v));
    }
    if let (Some(x), Some(y)) = (a.as_floats_ref(), b.as_floats_ref()) {
        return x.len() == y.len() && x.iter().zip(y.iter()).all(|(a, b)| a == b);
    }
    if let (Some(x), Some(y)) = (a.as_floats_ref(), b.as_list_ref()) {
        return x.len() == y.len() && x.iter().zip(y.iter()).all(|(f, v)| values_equal(&Value::Num(*f), v));
    }
    if let (Some(x), Some(y)) = (b.as_floats_ref(), a.as_list_ref()) {
        return x.len() == y.len() && x.iter().zip(y.iter()).all(|(f, v)| values_equal(&Value::Num(*f), v));
    }
    if let (Some(x), Some(y)) = (a.as_bytes_ref(), b.as_bytes_ref()) { return x == y; }
    if let (Some(x), Some(y)) = (a.as_buf_ref(), b.as_buf_ref()) { return Arc::ptr_eq(x, y); }
    if let (Some(x), Some(y)) = (a.as_matrix_ref(), b.as_matrix_ref()) {
        return x.width == y.width && x.flat.len() == y.flat.len() && x.flat.iter().zip(y.flat.iter()).all(|(a, b)| values_equal(a, b));
    }
    if let Some(mx) = a.as_matrix_ref() {
        if let Some(y) = b.as_list_ref() {
            return mx.nrows() == y.len() && (0..mx.nrows()).all(|i| values_equal(&mx.row_value(i), &y[i]));
        }
    }
    if let Some(mx) = b.as_matrix_ref() {
        if let Some(x) = a.as_list_ref() {
            return mx.nrows() == x.len() && (0..mx.nrows()).all(|i| values_equal(&mx.row_value(i), &x[i]));
        }
    }
    if let (Some(x), Some(y)) = (a.as_recs_ref(), b.as_recs_ref()) {
        return x.keys.len() == y.keys.len() && x.keys.iter().zip(y.keys.iter()).all(|(a, b)| a == b) && x.flat.len() == y.flat.len() && x.flat.iter().zip(y.flat.iter()).all(|(a, b)| values_equal(a, b));
    }
    if let Some(r) = a.as_recs_ref() {
        if let Some(y) = b.as_list_ref() {
            return r.nrows() == y.len() && (0..r.nrows()).all(|i| {
                let n = r.ncols;
                values_equal(&Value::recs_row_value(&r.keys, &r.flat[i * n..i * n + n]), &y[i])
            });
        }
    }
    if let Some(r) = b.as_recs_ref() {
        if let Some(x) = a.as_list_ref() {
            return r.nrows() == x.len() && (0..r.nrows()).all(|i| {
                let n = r.ncols;
                values_equal(&Value::recs_row_value(&r.keys, &r.flat[i * n..i * n + n]), &x[i])
            });
        }
    }
    if let (Some(x), Some(y)) = (a.as_map_ref(), b.as_map_ref()) {
        return x.len() == y.len() && x.iter().zip(y.iter()).all(|((k1, v1), (k2, v2))| k1 == k2 && values_equal(v1, v2));
    }
    false
}

fn index_value(av: Value, bv: Value, node: &str) -> Result<Value, AilError> {
    let idx_of = |i: &Value| -> Option<f64> {
        if let Some(v) = i.as_int() { Some(v as f64) } else { i.as_num() }
    };
    if let Some(xs) = av.as_list_ref() {
        if let Some(n) = idx_of(&bv) {
            let idx = n as isize;
            if idx < 0 || idx as usize >= xs.len() { return Err(err("E_INDEX", format!("index {n} out of range (len {})", xs.len()), node)); }
            return Ok(xs[idx as usize].clone());
        }
    }
    if let Some(xs) = av.as_ints_ref() {
        if let Some(n) = idx_of(&bv) {
            let idx = n as isize;
            if idx < 0 || idx as usize >= xs.len() { return Err(err("E_INDEX", format!("index {n} out of range (len {})", xs.len()), node)); }
            return Ok(Value::Int(xs[idx as usize]));
        }
    }
    if let Some(xs) = av.as_strs_ref() {
        if let Some(n) = idx_of(&bv) {
            let idx = n as isize;
            if idx < 0 || idx as usize >= xs.len() { return Err(err("E_INDEX", format!("index {n} out of range (len {})", xs.len()), node)); }
            return Ok(Value::str(xs.get_str(idx as usize)));
        }
    }
    if let Some(xs) = av.as_floats_ref() {
        if let Some(n) = idx_of(&bv) {
            let idx = n as isize;
            if idx < 0 || idx as usize >= xs.len() { return Err(err("E_INDEX", format!("index {n} out of range (len {})", xs.len()), node)); }
            return Ok(Value::Num(xs[idx as usize]));
        }
    }
    if let Some(bs) = av.as_bytes_ref() {
        if let Some(n) = idx_of(&bv) {
            let idx = n as isize;
            if idx < 0 || idx as usize >= bs.len() { return Err(err("E_INDEX", format!("index {n} out of range (len {})", bs.len()), node)); }
            return Ok(Value::Int(bs[idx as usize] as i64));
        }
    }
    if let Some(mx) = av.as_matrix_ref() {
        if let Some(n) = idx_of(&bv) {
            let idx = n as isize;
            let nrows = mx.nrows() as isize;
            if idx < 0 || idx >= nrows { return Err(err("E_INDEX", format!("index {n} out of range (len {})", nrows), node)); }
            return Ok(mx.row_value(idx as usize));
        }
    }
    if let Some(r) = av.as_recs_ref() {
        if let Some(n) = idx_of(&bv) {
            let idx = n as isize;
            let nrows = r.nrows() as isize;
            if idx < 0 || idx >= nrows { return Err(err("E_INDEX", format!("index {n} out of range (len {})", nrows), node)); }
            let i = idx as usize; let nc = r.ncols;
            return Ok(Value::recs_row_value(&r.keys, &r.flat[i * nc..i * nc + nc]));
        }
    }
    if let Some(m) = av.as_map_ref() {
        if let Some(k) = bv.as_str_ref() {
            return m.get(k).cloned().ok_or_else(|| err("E_INDEX", format!("key not found: {k}"), node));
        }
    }
    Err(err("E_INDEX", format!("cannot index {}", av.type_name()), node))
}

fn unary_value(op: &str, v: Value, node: &str) -> Result<Value, AilError> {
    match op {
        "!" => Ok(Value::Bool(!v.truthy())),
        "-" => {
    let __v = v;
    '__m: {
        if let Some(i) = __v.as_int() { break '__m Ok(i.checked_neg().map(Value::Int).unwrap_or(Value::Num(-(i as f64)))); }
        if let Some(n) = __v.as_num() { break '__m Ok(Value::Num(-n)); }
        break '__m Err(err("E_TYPE", "unary - expects number", node));
    }
},
        other => Err(err("E_RUNTIME", format!("unknown unary operator: {other}"), node)),
    }
}

fn static_op(op: &str) -> Option<&'static str> {
    match op {
        "+" => Some("+"), "-" => Some("-"), "*" => Some("*"), "/" => Some("/"), "%" => Some("%"),
        "==" => Some("=="), "!=" => Some("!="), "<" => Some("<"), "<=" => Some("<="), ">" => Some(">"), ">=" => Some(">="),
        _ => None,
    }
}

struct Compiler<'a> {
    params: &'a [String],
    locals: &'a [(&'a str, Value)],
    globals: &'a Arc<BTreeMap<String, Value>>,
    group: &'a [String],
    ops: Vec<Op>,
    consts: Vec<Value>,
    names: Vec<String>,
    patterns: Vec<Pattern>,
    pattern_vars: Vec<(String, u32)>,
    binding_depth: u32,
    self_name: Option<String>,
}

impl<'a> Compiler<'a> {
    fn name_idx(&mut self, name: &str) -> u32 {
        if let Some(i) = self.names.iter().position(|n| n == name) { return i as u32; }
        self.names.push(name.to_string());
        (self.names.len() - 1) as u32
    }
    fn const_idx(&mut self, v: Value) -> u32 {
        self.consts.push(v);
        (self.consts.len() - 1) as u32
    }
    fn resolve_ident(&mut self, name: &str) -> Option<Op> {
        if let Some((_, slot)) = self.pattern_vars.iter().rev().find(|(n, _)| n == name) {
            return Some(Op::Slot(*slot));
        }
        if let Some(i) = self.params.iter().rposition(|p| p == name) {
            return Some(Op::Param(i as u32));
        }
        if let Some(sn) = &self.self_name {
            if sn == name { return Some(Op::SelfRef); }
        }
        if let Some(i) = self.group.iter().position(|g| g == name) {
            return Some(Op::Rec(i as u32));
        }
        if let Some(i) = self.locals.iter().rposition(|(k, _)| *k == name) {
            return Some(Op::Captured(i as u32));
        }
        if self.globals.contains_key(name) {
            let idx = self.name_idx(name);
            return Some(Op::Global(idx));
        }
        if is_builtin(name) {
            let idx = self.name_idx(name);
            return Some(Op::Builtin(idx));
        }
        None
    }
    fn compile_t(&mut self, e: &Expr, tail: bool) -> Option<()> {
        match e {
            Expr::Nil => { let i = self.const_idx(Value::Nil); self.ops.push(Op::Const(i)); }
            Expr::Bool(b) => { let i = self.const_idx(Value::Bool(*b)); self.ops.push(Op::Const(i)); }
            Expr::Int(n) => { let i = self.const_idx(Value::Int(*n)); self.ops.push(Op::Const(i)); }
            Expr::Num(n) => { let i = self.const_idx(Value::Num(*n)); self.ops.push(Op::Const(i)); }
            Expr::Str(s) => { let i = self.const_idx(Value::str(s.clone())); self.ops.push(Op::Const(i)); }
            Expr::Ident(name) => { let op = self.resolve_ident(name)?; self.ops.push(op); }
            Expr::List(xs) => {
                for x in xs.iter() { self.compile_t(x, false)?; }
                self.ops.push(Op::List(xs.len() as u32));
            }
            Expr::Map(ps) => {
                for (k, v) in ps.iter() {
                    let ki = self.const_idx(Value::str(k.clone()));
                    self.ops.push(Op::Const(ki));
                    self.compile_t(v, false)?;
                }
                self.ops.push(Op::Map(ps.len() as u32));
            }
            Expr::Index(a, b) => {
                self.compile_t(a, false)?; self.compile_t(b, false)?;
                self.ops.push(Op::Index);
            }
            Expr::Unary(op, e) => {
                let s = match op.as_str() { "!" => "!", "-" => "-", _ => return None };
                self.compile_t(e, false)?;
                self.ops.push(Op::Unary(s));
            }
            Expr::Binary(op, a, b) => {
                if op == "&&" {
                    self.compile_t(a, false)?;
                    let j = self.ops.len();
                    self.ops.push(Op::JumpIfFalse(0));
                    self.ops.push(Op::Pop);
                    self.compile_t(b, false)?;
                    let end = self.ops.len() as u32;
                    self.ops[j] = Op::JumpIfFalse(end);
                    return Some(());
                }
                if op == "||" {
                    self.compile_t(a, false)?;
                    let j = self.ops.len();
                    self.ops.push(Op::JumpIfTrue(0));
                    self.ops.push(Op::Pop);
                    self.compile_t(b, false)?;
                    let end = self.ops.len() as u32;
                    self.ops[j] = Op::JumpIfTrue(end);
                    return Some(());
                }
                let sop = static_op(op)?;
                self.compile_t(a, false)?;
                self.compile_t(b, false)?;
                self.ops.push(Op::Binary(sop));
            }
            Expr::Call(callee, args) => {
                if tail {
                    if let Expr::Ident(name) = &**callee {
                        if !self.params.iter().any(|p| p == name) && !self.locals.iter().any(|(k, _)| k == name) && !self.globals.contains_key(name) {
                            if let Some(sn) = &self.self_name {
                                if sn == name && args.len() == self.params.len() {
                                    for a in args { self.compile_t(a, false)?; }
                                    self.ops.push(Op::TailSelf(args.len() as u32));
                                    return Some(());
                                }
                            }
                            if let Some(gi) = self.group.iter().position(|g| g == name) {
                                for a in args { self.compile_t(a, false)?; }
                                self.ops.push(Op::TailRec(gi as u32, args.len() as u32));
                                return Some(());
                            }
                        }
                    }
                }
                if let Expr::Ident(name) = &**callee {
                    if !self.params.iter().any(|p| p == name)
                        && !self.locals.iter().any(|(k, _)| k == name)
                        && !self.globals.contains_key(name)
                        && is_builtin(name)
                    {
                        for a in args { self.compile_t(a, false)?; }
                        let idx = self.name_idx(name);
                        self.ops.push(Op::CallBuiltin(idx, args.len() as u32));
                        return Some(());
                    }
                }
                self.compile_t(callee, false)?;
                for a in args { self.compile_t(a, false)?; }
                self.ops.push(Op::Call(args.len() as u32));
            }
            Expr::Hole { contract, hint, must } => {
                if hint.is_some() || must.is_some() { return None; }
                self.ops.push(Op::Hole(contract.clone()));
            }
            Expr::When { subject, arms } => self.compile_when(subject, arms, tail)?,
            Expr::Let(..) => return None,
            Expr::Lambda { .. } => return None,
        }
        Some(())
    }

    fn compile_when(&mut self, subject: &Expr, arms: &[crate::ast::Arm], tail: bool) -> Option<()> {
        self.compile_t(subject, false)?;
        self.ops.push(Op::WhenEnter);
        let mut end_jumps: Vec<usize> = Vec::new();
        for arm in arms {
            let pat_idx = self.patterns.len() as u32;
            self.patterns.push(arm.pattern.clone());
            let mut names: Vec<String> = Vec::new();
            pattern_bind_names(&arm.pattern, &mut names);
            names.sort();
            names.dedup();
            let n = names.len() as u32;
            for name in &names {
                self.pattern_vars.push((name.clone(), self.binding_depth));
                self.binding_depth += 1;
            }
            let pat_op_idx = self.ops.len();
            self.ops.push(Op::Pattern(pat_idx, 0, n));

            let mut guard_fail_jump: Option<usize> = None;
            if let Some(g) = &arm.guard {
                self.compile_t(g, false)?;
                guard_fail_jump = Some(self.ops.len());
                self.ops.push(Op::JumpIfFalse(0));
                self.ops.push(Op::Pop);
            }
            self.compile_t(&arm.body, tail)?;
            self.ops.push(Op::WhenEnd(n));
            let jend = self.ops.len();
            self.ops.push(Op::Jump(0));
            end_jumps.push(jend);

            let fail_target = match guard_fail_jump {
                Some(j) => {
                    let gf = self.ops.len() as u32;
                    self.ops[j] = Op::JumpIfFalse(gf);
                    self.ops.push(Op::Pop);
                    self.ops.push(Op::PopSlots(n));
                    let jskip = self.ops.len();
                    self.ops.push(Op::Jump(0));
                    let after = self.ops.len() as u32;
                    self.ops[jskip] = Op::Jump(after);
                    after
                }
                None => self.ops.len() as u32,
            };
            self.ops[pat_op_idx] = Op::Pattern(pat_idx, fail_target, n);

            for _ in 0..n { self.pattern_vars.pop(); }
            self.binding_depth -= n;
        }
        self.ops.push(Op::WhenNoMatch);
        let end = self.ops.len() as u32;
        for j in end_jumps { self.ops[j] = Op::Jump(end); }
        Some(())
    }
}

fn pattern_bind_names(p: &Pattern, out: &mut Vec<String>) {
    match p {
        Pattern::Bind(n, _) => out.push(n.clone()),
        Pattern::List(xs) => for x in xs.iter() { pattern_bind_names(x, out); },
        Pattern::Map(fs) => for (_, x) in fs { pattern_bind_names(x, out); },
        _ => {}
    }
}

fn compile_lambda(params: &[String], locals: &[(&str, Value)], body: &Expr, globals: &Arc<BTreeMap<String, Value>>, self_name: Option<&str>, group: &[String]) -> Option<Proto> {
    let mut c = Compiler {
        params, locals, globals, group,
        ops: Vec::new(), consts: Vec::new(), names: Vec::new(),
        patterns: Vec::new(), pattern_vars: Vec::new(), binding_depth: 0,
        self_name: self_name.map(|s| s.to_string()),
    };
    c.compile_t(body, true)?;
    Some(Proto { ops: c.ops, consts: c.consts, names: c.names, patterns: c.patterns })
}

fn run_proto(proto: &Arc<Proto>, l: &Arc<crate::value::Lambda>, args: &[Value], node: &str, holes: &HashMap<String, Value>) -> Result<Value, AilError> {
    let mut stack: Vec<Value> = Vec::with_capacity(16);
    run_proto_stack(proto, &l, args, &mut stack, node, holes)
}

fn run_proto_stack(proto: &Arc<Proto>, l: &Arc<crate::value::Lambda>, args: &[Value], stack: &mut Vec<Value>, node: &str, holes: &HashMap<String, Value>) -> Result<Value, AilError> {
    let mut cur_l: Arc<crate::value::Lambda> = Arc::clone(l);
    let mut cur_proto: Arc<Proto> = Arc::clone(proto);
    let mut owned: Option<Vec<Value>> = None;
    'restart: loop {
    let l2 = Arc::clone(&cur_l);
    let proto2 = Arc::clone(&cur_proto);
    let args: &[Value] = match &owned { Some(v) => v.as_slice(), None => args };
    stack.clear();
    let ops = &proto2.ops;
    let mut ip: usize = 0;
    let mut when_stack: Vec<Value> = Vec::new();
    let mut bindings: Vec<Value> = Vec::new();
    while ip < ops.len() {
        match &ops[ip] {
            Op::Const(i) => stack.push(proto2.consts[*i as usize].clone()),
            Op::Param(i) => stack.push(args[*i as usize].clone()),
            Op::Captured(i) => stack.push(l2.locals[*i as usize].1.clone()),
            Op::Global(i) => {
                let name = &proto2.names[*i as usize];
                match l2.globals.get(name) {
                    Some(v) => stack.push(v.clone()),
                    None => return Err(err("E_UNBOUND", format!("unbound name: {name}"), node)),
                }
            }
            Op::Builtin(i) => stack.push(Value::builtin(proto2.names[*i as usize].clone())),
            Op::List(n) => {
                let n = *n as usize;
                if n <= SMALL_LIST_CAP {
                    let mut items: [Value; SMALL_LIST_CAP] = std::array::from_fn(|_| Value::Nil);
                    for i in (0..n).rev() { items[i] = stack.pop().unwrap_or(Value::Nil); }
                    stack.push(Value::small_list(n, items));
                } else {
                    let start = stack.len() - n;
                    let items: Vec<Value> = stack.drain(start..).collect();
                    stack.push(Value::list(items));
                }
            }
            Op::Map(n) => {
                let n = *n as usize;
                let mut entries: Vec<(Arc<String>, Value)> = Vec::with_capacity(n);
                for _ in 0..n {
                    let v = stack.pop().unwrap_or(Value::Nil);
                    let k = stack.pop().unwrap_or(Value::Nil);
                    let key = k.str_arc().unwrap_or_else(|| Arc::new(String::new()));
                    entries.push((key, v));
                }
                entries.reverse();
                if n <= 4 {
                    let mut it = entries.into_iter();
                    stack.push(match n {
                        0 => Value::record(Vec::new()),
                        1 => Value::record1(it.next().unwrap()),
                        2 => Value::record2(it.next().unwrap(), it.next().unwrap()),
                        3 => Value::record3(it.next().unwrap(), it.next().unwrap(), it.next().unwrap()),
                        _ => Value::record4(it.next().unwrap(), it.next().unwrap(), it.next().unwrap(), it.next().unwrap()),
                    });
                } else {
                    stack.push(Value::record(entries));
                }
            }
            Op::Index => {
                let idx = stack.pop().unwrap_or(Value::Nil);
                let container = stack.pop().unwrap_or(Value::Nil);
                stack.push(index_value(container, idx, node)?);
            }
            Op::Unary(op) => {
                let v = stack.pop().unwrap_or(Value::Nil);
                stack.push(unary_value(op, v, node)?);
            }
            Op::Binary(op) => {
                let b = stack.pop().unwrap_or(Value::Nil);
                let a = stack.pop().unwrap_or(Value::Nil);
                if let (Some(x), Some(y)) = (a.as_int(), b.as_int()) {
                    let fast = match *op {
                        "+" => Some(int_or_num(x as i128 + y as i128)),
                        "-" => Some(x.checked_sub(y).map(Value::Int).unwrap_or(Value::Num(x as f64 - y as f64))),
                        "*" => Some(x.checked_mul(y).map(Value::Int).unwrap_or(Value::Num(x as f64 * y as f64))),
                        "/" => {
                            if y == 0 { return Err(err("E_TYPE", "division by zero", node)); }
                            if x % y == 0 { Some(Value::Int(x / y)) } else { Some(Value::Num(x as f64 / y as f64)) }
                        }
                        "%" => {
                            if y == 0 { return Err(err("E_TYPE", "division by zero", node)); }
                            Some(Value::Int(x % y))
                        }
                        "==" => Some(Value::Bool(x == y)),
                        "!=" => Some(Value::Bool(x != y)),
                        "<" => Some(Value::Bool(x < y)),
                        "<=" => Some(Value::Bool(x <= y)),
                        ">" => Some(Value::Bool(x > y)),
                        ">=" => Some(Value::Bool(x >= y)),
                        _ => None,
                    };
                    match fast {
                        Some(v) => { stack.push(v); }
                        None => { stack.push(eval_binary(op, a, b, node)?); }
                    }
                } else {
                    stack.push(eval_binary(op, a, b, node)?);
                }
            }
            Op::JumpIfFalse(target) => {
                if !stack.last().map(|v| v.truthy()).unwrap_or(false) { ip = *target as usize; continue; }
            }
            Op::JumpIfTrue(target) => {
                if stack.last().map(|v| v.truthy()).unwrap_or(false) { ip = *target as usize; continue; }
            }
            Op::Pop => { stack.pop(); }
            Op::CallBuiltin(name_i, argc) => {
                let n = *argc as usize;
                let start = stack.len() - n;
                let args: Vec<Value> = stack.drain(start..).collect();
                let name = proto2.names[*name_i as usize].clone();
                stack.push(call_builtin(&name, args, node, holes)?);
            }
            Op::Jump(target) => { ip = *target as usize; continue; }
            Op::SelfRef => {
                stack.push(Value::Lambda(Arc::clone(&l2)));
            }
            Op::Rec(i) => {
                let lam = l2.group.as_ref().and_then(|g| g.get()).and_then(|ms| ms.get(*i as usize)).map(|(_, m)| m.clone());
                match lam {
                    Some(m) => stack.push(Value::Lambda(m)),
                    None => return Err(err("E_UNBOUND", "recursive group member is not initialized", node)),
                }
            }
            Op::Slot(i) => {
                let v = bindings.get(*i as usize).cloned().ok_or_else(|| err("E_RUNTIME", "pattern slot out of range", node))?;
                stack.push(v);
            }
            Op::PopSlots(n) => {
                let n = *n as usize;
                let len = bindings.len().saturating_sub(n);
                bindings.truncate(len);
            }
            Op::Hole(contract) => match holes.get(node) {
                Some(v) => {
                    if contract.matches(v) { stack.push(v.clone()); }
                    else { return Err(err("E_CONTRACT", format!("hole for `{node}` violates {} (got {})", contract.show(), v.display()), node)); }
                }
                None => return Err(err("E_HOLE", format!("unresolved hole in node `{node}` (contract {})", contract.show()), node)),
            },
            Op::WhenEnter => {
                let subject = stack.pop().unwrap_or(Value::Nil);
                when_stack.push(subject);
            }
            Op::Pattern(idx, fail, n) => {
                let subject = when_stack.last().cloned().unwrap_or(Value::Nil);
                let pat = &proto2.patterns[*idx as usize];
                // Hot literal/wildcard/single-bind patterns skip the BTreeMap allocation.
                let mut fast = true;
                match pat {
                    Pattern::Wild if *n == 0 => {}
                    Pattern::Bind(_, None) if *n == 1 => { bindings.push(subject.clone()); }
                    Pattern::Nil | Pattern::Bool(_) | Pattern::Num(_) | Pattern::Str(_) if *n == 0 => {
                        let ok = match pat {
                            Pattern::Nil => subject.is_nil(),
                            Pattern::Bool(b) => subject.as_bool() == Some(*b),
                            Pattern::Num(x) => if let Some(i) = subject.as_int() { (i as f64) == *x } else { subject.as_num().map(|y| y == *x).unwrap_or(false) },
                            Pattern::Str(st) => subject.as_str_ref().map(|x| x == st.as_str()).unwrap_or(false),
                            _ => unreachable!(),
                        };
                        if !ok { ip = *fail as usize; continue; }
                    }
                    _ => { fast = false; }
                }
                if !fast {
                    match try_match(pat, &subject) {
                        Some(binds) => {
                            if binds.len() as u32 != *n {
                                return Err(err("E_RUNTIME", "internal: pattern binding count mismatch", node));
                            }
                            for (_, v) in binds { bindings.push(v); }
                        }
                        None => { ip = *fail as usize; continue; }
                    }
                }
            }
            Op::WhenEnd(n) => {
                when_stack.pop();
                let n = *n as usize;
                let len = bindings.len().saturating_sub(n);
                bindings.truncate(len);
            }
            Op::WhenNoMatch => {
                when_stack.pop();
                return Err(err("E_MATCH", "no pattern arm matched", node));
            }
            Op::Call(argc) => {
                let n = *argc as usize;
                let start = stack.len() - n;
                let args: Vec<Value> = stack.drain(start..).collect();
                let callee = stack.pop().unwrap_or(Value::Nil);
                {
    let __v = callee;
    '__m: {
        if let Some(name) = __v.as_builtin() { break '__m stack.push(call_builtin(name.as_str(), args, node, holes)?); }
        if let Some(inner) = __v.as_lambda() { break '__m stack.push(call_lambda(&inner, &args, node, holes)?); }
        if let Some(f) = __v.as_native() { break '__m stack.push(native_call(&f, &args, node)?); }
        { let other = __v; return Err(err("E_RUNTIME", format!("{} is not callable", other.display()), node)); }
    }
}
            }
            Op::TailSelf(argc) => {
                let n = *argc as usize;
                let start = stack.len() - n;
                let new_args: Vec<Value> = stack.drain(start..).collect();
                owned = Some(new_args);
                continue 'restart;
            }
            Op::TailRec(gi, argc) => {
                let n = *argc as usize;
                let start = stack.len() - n;
                let new_args: Vec<Value> = stack.drain(start..).collect();
                let member = l2.group.as_ref().and_then(|g| g.get()).and_then(|ms| ms.get(*gi as usize)).map(|(_, m)| m.clone());
                match member {
                    Some(m) => {
                        if new_args.len() != m.params.len() {
                            return Err(err("E_ARITY", format!("lambda expects {} args, got {}", m.params.len(), new_args.len()), node));
                        }
                        let p = m.proto.clone();
                        match p {
                            Some(p) => {
                                cur_l = m;
                                cur_proto = p;
                                owned = Some(new_args);
                                continue 'restart;
                            }
                            None => return call_lambda(&m, &new_args, node, holes),
                        }
                    }
                    None => return Err(err("E_UNBOUND", "recursive group member is not initialized", node)),
                }
            }
        }
        ip += 1;
    }
    return stack.pop().ok_or_else(|| err("E_RUNTIME", "empty bytecode stack", node));
    }
}

// ---------- builtins ----------
fn call_value(f: &Value, args: &[Value], node: &str, holes: &HashMap<String, Value>) -> Result<Value, AilError> {
    {
    let __v = f;
    '__m: {
        if let Some(l) = __v.as_lambda() { break '__m call_lambda(&l, args, node, holes); }
        if let Some(nf) = __v.as_native() { break '__m native_call(&nf, args, node); }
        if let Some(name) = __v.as_builtin() { break '__m call_builtin(name.as_str(), args.to_vec(), node, holes); }
        { let other = __v; break '__m Err(err("E_TYPE", format!("expected a function, got {}", other.type_name()), node)); }
    }
}
}

fn apply_fn(f: &Value, arg: Value, node: &str, holes: &HashMap<String, Value>) -> Result<Value, AilError> {
    {
    let __v = f;
    '__m: {
        if let Some(l) = __v.as_lambda() { break '__m call_lambda(&l, &[arg], node, holes); }
        if let Some(f) = __v.as_native() { break '__m native_call(&f, &[arg], node); }
        if let Some(name) = __v.as_builtin() { break '__m call_builtin(name.as_str(), vec![arg], node, holes); }
        { let other = __v; break '__m Err(err("E_TYPE", format!("expected a function, got {}", other.type_name()), node)); }
    }
}
}

fn need_args(name: &str, args: &[Value], min: usize, max: usize, node: &str) -> Result<(), AilError> {
    if args.len() < min || args.len() > max {
        return Err(err("E_ARITY", format!("{name}: expects {min}..={max} args, got {}", args.len()), node));
    }
    Ok(())
}

fn as_str(v: &Value, what: &str, node: &str) -> Result<String, AilError> {
    {
    let __v = v;
    '__m: {
        if let Some(s) = __v.as_str() { break '__m Ok((*s).clone()); }
        { let other = __v; break '__m Err(err("E_TYPE", format!("{what}: string expected, got {}", other.type_name()), node)); }
    }
}
}

// ---------- interpreter fast path for builtin(range(...)) consumers ----------
fn static_int_bound(e: &Expr, globals: &Arc<BTreeMap<String, Value>>, locals: &[(&str, Value)]) -> Option<i64> {
    match e {
        Expr::Int(i) => Some(*i),
        Expr::Unary(op, x) if op == "-" => match &**x { Expr::Int(i) => i.checked_neg(), _ => None },
        Expr::Ident(n) => lookup(n, globals, locals).and_then(|v| v.as_int()),
        _ => None,
    }
}

fn range_args_bounds<'a>(e: &'a Expr) -> Option<&'a [Expr]> {
    if let Expr::Call(callee, args) = e {
        if let Expr::Ident(name) = &**callee {
            if name == "range" && (args.len() == 1 || args.len() == 2) { return Some(args.as_slice()); }
        }
    }
    None
}

fn static_range_bounds(e: &Expr, globals: &Arc<BTreeMap<String, Value>>, locals: &[(&str, Value)]) -> Option<(i64, i64)> {
    let rargs = range_args_bounds(e)?;
    if rargs.len() == 1 {
        Some((0, static_int_bound(&rargs[0], globals, locals)?))
    } else {
        Some((static_int_bound(&rargs[0], globals, locals)?, static_int_bound(&rargs[1], globals, locals)?))
    }
}

fn build_range_list(rs: i64, re: i64, node: &str) -> Result<Value, AilError> {
    call_builtin("range", vec![Value::Int(rs), Value::Int(re)], node, &HashMap::new())
}

enum StrPart { Lit(String), Num(Option<Vec<FOp>>) }

fn parse_str_template(e: &Expr, params: &[String]) -> Option<Vec<StrPart>> {
    match e {
        Expr::Str(s) => Some(vec![StrPart::Lit(s.clone())]),
        Expr::Call(callee, args) if args.len() == 1 => {
            if !matches!(&**callee, Expr::Ident(n) if n == "str") { return None; }
            if matches!(&args[0], Expr::Ident(p) if p == &params[0]) {
                return Some(vec![StrPart::Num(None)]);
            }
            if let Expr::Str(s) = &args[0] { return Some(vec![StrPart::Lit(s.clone())]); }
            parse_num_expr(&args[0], params).map(|f| vec![StrPart::Num(Some(f))])
        }
        Expr::Binary(op, a, b) if op == "+" => {
            let mut v = parse_str_template(a, params)?;
            v.extend(parse_str_template(b, params)?);
            Some(v)
        }
        _ => None,
    }
}

fn try_fast_range_call(
    fname: &str, args: &[Expr],
    globals: &Arc<BTreeMap<String, Value>>, locals: &[(&str, Value)],
    node: &str, holes: &HashMap<String, Value>,
) -> Option<Result<Value, AilError>> {
    if !is_builtin(fname) || lookup(fname, globals, locals).is_some() { return None; }
    let range_expr: &Expr = match fname {
        "sum" if args.len() == 1 => &args[0],
        "fold" if args.len() == 3 => &args[0],
        "map" | "filter" | "all" | "any" | "find" | "find_index" if args.len() == 2 => &args[0],
        _ => return None,
    };
    let (rs, re) = static_range_bounds(range_expr, globals, locals)?;
    match fname {
        "sum" => {
            let n: i128 = if re > rs { (re as i128).checked_sub(rs as i128)? } else { 0 };
            if n == 0 { return Some(Ok(int_or_num(0))); }
            let a = (rs as i128).checked_mul(2)?.checked_add(n)?.checked_sub(1)?;
            let total = a.checked_mul(n)?.checked_div(2)?;
            Some(Ok(int_or_num(total)))
        }
        "fold" => {
            let init = match eval_expr(&args[1], globals, locals, node, holes) { Ok(v) => v, Err(e) => return Some(Err(e)) };
            let lam = match eval_expr(&args[2], globals, locals, node, holes) { Ok(v) => v, Err(e) => return Some(Err(e)) };
            if let (Some(start), Some(l)) = (init.as_int(), lam.as_lambda()) {
                if l.params.len() == 2 && l.locals.is_empty() {
                    if let Some((p, plus)) = fold_rhs_poly(&l.body, &l.params[0], &l.params[1]) {
                        if let Some(r) = fold_poly_iter(rs..re, start, p, plus) {
                            return Some(Ok(Value::Int(r)));
                        }
                    }
                    if let Some(ne) = parse_num_expr(&l.body, &l.params) {
                        let mut acc = start as i128;
                        let mut ok = true;
                        let mut k = rs;
                        while k < re {
                            match eval_num_expr(&ne, &[acc, k as i128]) {
                                Some(v) => acc = v,
                                None => { ok = false; break; }
                            }
                            k += 1;
                        }
                        if ok { return Some(Ok(Value::Int(acc as i64))); }
                    }
                }
            }
            let list = match build_range_list(rs, re, node) { Ok(v) => v, Err(e) => return Some(Err(e)) };
            Some(call_builtin("fold", vec![list, init, lam], node, holes))
        }
        "map" => {
            let lam = match eval_expr(&args[1], globals, locals, node, holes) { Ok(v) => v, Err(e) => return Some(Err(e)) };
            if let Some(l) = lam.as_lambda() {
                if l.params.len() == 1 && l.locals.is_empty() {
                    let cap = if re > rs { ((re as i128 - rs as i128).min(50_000_000)) as usize } else { 0 };
                    if let Some(p) = poly2_from_expr(&l.body, &l.params[0]) {
                        if let Some(out) = map_poly_iter(rs..re, p, cap) {
                            return Some(Ok(Value::ints(out)));
                        }
                    }
                    if let Some(parts) = parse_str_template(&l.body, &l.params) {
                        let mut est = 1usize;
                        for p in &parts { match p { StrPart::Lit(s) => est += s.len(), StrPart::Num(_) => est += 6 } }
                        let mut data = String::with_capacity(cap.saturating_mul(est).saturating_add(1));
                        let mut offsets: Vec<usize> = Vec::with_capacity(cap.saturating_add(1));
                        offsets.push(0);
                        let mut ok = true;
                        for k in rs..re {
                            for part in &parts {
                                match part {
                                    StrPart::Lit(s) => data.push_str(s),
                                    StrPart::Num(None) => { use std::fmt::Write; let _ = write!(&mut data, "{k}"); }
                                    StrPart::Num(Some(fe)) => {
                                        match eval_num_expr(fe, &[k as i128]) {
                                            Some(v) => { use std::fmt::Write; let _ = write!(&mut data, "{}", v as i64); }
                                            None => { ok = false; break; }
                                        }
                                    }
                                }
                            }
                            if !ok { break; }
                            offsets.push(data.len());
                        }
                        if ok { return Some(Ok(Value::strs_from_raw(data, offsets))); }
                    }
                    if let Expr::Map(pairs) = &l.body {
                        if pairs.iter().all(|(_, e)| expr_is_pure_arith(e, false)) {
                            let mut sorted: Vec<&(Arc<String>, Expr)> = pairs.iter().collect();
                            sorted.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
                            let mut fops: Vec<(&Arc<String>, Vec<FOp>)> = Vec::new();
                            let mut ok = true;
                            for (k, e) in sorted.iter() {
                                if let Some(fe) = parse_num_expr(e, &l.params) { fops.push((k, fe)); } else { ok = false; break; }
                            }
                            if ok {
                                let keys: Vec<Arc<String>> = sorted.iter().map(|(k, _)| k.clone()).collect();
                                let ncols = keys.len();
                                if ncols > 0 {
                                    let mut flat: Vec<Value> = Vec::with_capacity(cap * ncols);
                                    let mut succ = true;
                                    for k in rs..re {
                                        for (_, fe) in &fops {
                                            match eval_num_expr(fe, &[k as i128]) { Some(v) => flat.push(Value::Int(v as i64)), None => { succ = false; break; } }
                                        }
                                        if !succ { break; }
                                    }
                                    if succ { return Some(Ok(Value::recs(keys, flat))); }
                                }
                            }
                        }
                    }
                    if let Expr::List(items) = &l.body {
                        if (1..=4).contains(&items.len()) && items.iter().all(|e| expr_is_pure_arith(e, false)) {
                            let mut fops: Vec<Vec<FOp>> = Vec::new();
                            let mut ok = true;
                            for e in items.iter() {
                                if let Some(fe) = parse_num_expr(e, &l.params) { fops.push(fe); } else { ok = false; break; }
                            }
                            if ok {
                                let width = fops.len();
                                let mut flat: Vec<Value> = Vec::with_capacity(cap * width);
                                let mut succ = true;
                                for k in rs..re {
                                    for fe in &fops {
                                        match eval_num_expr(fe, &[k as i128]) { Some(v) => flat.push(Value::Int(v as i64)), None => { succ = false; break; } }
                                    }
                                    if !succ { break; }
                                }
                                if succ { return Some(Ok(Value::matrix(width, flat))); }
                            }
                        }
                    }
                    if let Some(fp) = parse_float_expr(&l.body, &l.params, &[false]) {
                        let mut out: Vec<f64> = Vec::with_capacity(cap);
                        if let Some((op, c)) = float_prog_simple_unary_map(&fp) {
                            match op {
                                0 if c == 0.0 => { for k in rs..re { out.push(k as f64); } }
                                0 => { for k in rs..re { out.push(k as f64 + c); } }
                                1 => { for k in rs..re { out.push(k as f64 - c); } }
                                2 => { for k in rs..re { out.push(k as f64 * c); } }
                                3 => { for k in rs..re { out.push(k as f64 / c); } }
                                _ => { for k in rs..re { out.push(k as f64 % c); } }
                            }
                            return Some(Ok(Value::floats(out)));
                        }
                        let mut ok = true;
                        for k in rs..re {
                            match eval_float_expr(&fp, &[k as f64]) { Some(v) => out.push(v), None => { ok = false; break; } }
                        }
                        if ok { return Some(Ok(Value::floats(out))); }
                    }
                    if let Some(ne) = parse_num_expr(&l.body, &l.params) {
                        let mut out: Vec<i64> = Vec::with_capacity(cap);
                        let mut ok = true;
                        let mut k = rs;
                        while k < re {
                            match eval_num_expr(&ne, &[k as i128]) {
                                Some(v) => out.push(v as i64),
                                None => { ok = false; break; }
                            }
                            k += 1;
                        }
                        if ok { return Some(Ok(Value::ints(out))); }
                    }
                }
            }
            let list = match build_range_list(rs, re, node) { Ok(v) => v, Err(e) => return Some(Err(e)) };
            Some(call_builtin("map", vec![list, lam], node, holes))
        }
        "filter" | "all" | "any" | "find" | "find_index" => {
            let lam = match eval_expr(&args[1], globals, locals, node, holes) { Ok(v) => v, Err(e) => return Some(Err(e)) };
            if let Some(l) = lam.as_lambda() {
                if l.params.len() == 1 && l.locals.is_empty() {
                    if let Some(pr) = pred_from_expr(&l.body, &l.params[0]) {
                        match fname {
                            "filter" => {
                                if let Some(out) = filter_pred_iter(rs..re, &pr) {
                                    return Some(Ok(Value::ints(out)));
                                }
                            }
                            "all" | "any" => {
                                let want_all = fname == "all";
                                let mut ok = true;
                                let mut res = want_all;
                                for k in rs..re {
                                    match pred_eval(&pr, k) {
                                        Some(true) => { if !want_all { res = true; break; } }
                                        Some(false) => { if want_all { res = false; break; } }
                                        None => { ok = false; break; }
                                    }
                                }
                                if ok { return Some(Ok(Value::Bool(res))); }
                            }
                            "find" | "find_index" => {
                                let mut ok = true;
                                let mut found: Value = if fname == "find" { Value::Nil } else { Value::Int(-1) };
                                for k in rs..re {
                                    match pred_eval(&pr, k) {
                                        Some(true) => { found = if fname == "find" { Value::Int(k) } else { Value::Int(k - rs) }; break; }
                                        Some(false) => {}
                                        None => { ok = false; break; }
                                    }
                                }
                                if ok { return Some(Ok(found)); }
                            }
                            _ => {}
                        }
                    }
                    if let Some(be) = parse_bool_expr(&l.body, &l.params) {
                        let mut ok = true;
                        match fname {
                            "filter" => {
                                let mut out: Vec<i64> = Vec::new();
                                let mut k = rs;
                                while k < re {
                                    match eval_bool_expr(&be, &[k as i128]) {
                                        Some(true) => out.push(k),
                                        Some(false) => {}
                                        None => { ok = false; break; }
                                    }
                                    k += 1;
                                }
                                if ok { return Some(Ok(Value::ints(out))); }
                            }
                            "all" | "any" => {
                                let want_all = fname == "all";
                                let mut res = want_all;
                                let mut k = rs;
                                while k < re {
                                    match eval_bool_expr(&be, &[k as i128]) {
                                        Some(b) => { if want_all && !b { res = false; break; } if !want_all && b { res = true; break; } }
                                        None => { ok = false; break; }
                                    }
                                    k += 1;
                                }
                                if ok { return Some(Ok(Value::Bool(res))); }
                            }
                            "find" | "find_index" => {
                                let mut found: Value = if fname == "find" { Value::Nil } else { Value::Int(-1) };
                                let mut k = rs;
                                while k < re {
                                    match eval_bool_expr(&be, &[k as i128]) {
                                        Some(true) => { found = if fname == "find" { Value::Int(k) } else { Value::Int(k - rs) }; break; }
                                        Some(false) => {}
                                        None => { ok = false; break; }
                                    }
                                    k += 1;
                                }
                                if ok { return Some(Ok(found)); }
                            }
                            _ => {}
                        }
                    }
                }
            }
            let list = match build_range_list(rs, re, node) { Ok(v) => v, Err(e) => return Some(Err(e)) };
            Some(call_builtin(fname, vec![list, lam], node, holes))
        }
        _ => None,
    }
}

// ---------- fast numeric/bool expression evaluation for interpreter builtins ----------
#[derive(Clone, Copy)]
enum FOp {
    Param(u8),
    Const(i128),
    Neg,
    Not,
    Add, Sub, Mul, Rem,
    Eq, Ne, Lt, Le, Gt, Ge,
    And, Or,
}

type NumExpr = Vec<FOp>;
type BoolExpr = Vec<FOp>;

fn compile_num_into(e: &Expr, params: &[String], out: &mut Vec<FOp>) -> Option<()> {
    match e {
        Expr::Int(i) => out.push(FOp::Const(*i as i128)),
        Expr::Ident(n) => {
            let idx = params.iter().position(|p| p == n)?;
            if idx > 255 { return None; }
            out.push(FOp::Param(idx as u8));
        }
        Expr::Unary(op, x) if op == "-" => { compile_num_into(x, params, out)?; out.push(FOp::Neg); }
        Expr::Binary(op, a, b) => {
            let inst = match op.as_str() {
                "+" => FOp::Add, "-" => FOp::Sub, "*" => FOp::Mul, "%" => FOp::Rem,
                _ => return None,
            };
            compile_num_into(a, params, out)?;
            compile_num_into(b, params, out)?;
            out.push(inst);
        }
        _ => return None,
    }
    Some(())
}

fn compile_bool_into(e: &Expr, params: &[String], out: &mut Vec<FOp>) -> Option<()> {
    match e {
        Expr::Bool(b) => out.push(FOp::Const(if *b { 1 } else { 0 })),
        Expr::Unary(op, x) if op == "!" => { compile_bool_into(x, params, out)?; out.push(FOp::Not); }
        Expr::Binary(op, a, b) if op == "&&" || op == "||" => {
            compile_bool_into(a, params, out)?;
            compile_bool_into(b, params, out)?;
            out.push(if op == "&&" { FOp::And } else { FOp::Or });
        }
        Expr::Binary(op, a, b) if matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=") => {
            let inst = match op.as_str() {
                "==" => FOp::Eq, "!=" => FOp::Ne, "<" => FOp::Lt, "<=" => FOp::Le, ">" => FOp::Gt, ">=" => FOp::Ge,
                _ => return None,
            };
            compile_num_into(a, params, out)?;
            compile_num_into(b, params, out)?;
            out.push(inst);
        }
        _ => return None,
    }
    Some(())
}

fn valid_prog(prog: &[FOp]) -> bool {
    let mut depth: i32 = 0;
    for op in prog {
        match op {
            FOp::Param(_) | FOp::Const(_) => depth += 1,
            FOp::Neg | FOp::Not => {}
            _ => depth -= 1,
        }
        if depth < 1 || depth > 16 { return false; }
    }
    depth == 1
}

fn parse_num_expr(e: &Expr, params: &[String]) -> Option<NumExpr> {
    let mut out = Vec::new();
    compile_num_into(e, params, &mut out)?;
    if !valid_prog(&out) { return None; }
    Some(out)
}

fn parse_bool_expr(e: &Expr, params: &[String]) -> Option<BoolExpr> {
    let mut out = Vec::new();
    compile_bool_into(e, params, &mut out)?;
    if !valid_prog(&out) { return None; }
    Some(out)
}

#[inline(always)]
fn eval_num_expr(prog: &NumExpr, vals: &[i128]) -> Option<i128> {
    // Operand values stay within i64 (callers range-check state); i64 checked ops avoid the
    // 128-bit arithmetic + post-op range checks on this hot interpreter path. Overflow/div-zero
    // still returns None so the generic path replays the exact AIL semantics.
    let mut st = std::mem::MaybeUninit::<[i64; 16]>::uninit();
    let mut sp: usize = 0;
    unsafe {
        let base = st.as_mut_ptr() as *mut i64;
        for op in prog {
            match *op {
                FOp::Param(i) => {
                    if (i as usize) >= vals.len() { return None; }
                    let v = *vals.get_unchecked(i as usize);
                    if v < i64::MIN as i128 || v > i64::MAX as i128 { return None; }
                    *base.add(sp) = v as i64;
                    sp += 1;
                }
                FOp::Const(c) => {
                    if c < i64::MIN as i128 || c > i64::MAX as i128 { return None; }
                    *base.add(sp) = c as i64;
                    sp += 1;
                }
                FOp::Neg => {
                    let p = base.add(sp - 1);
                    *p = (*p).checked_neg()?;
                }
                FOp::Not => {
                    let p = base.add(sp - 1);
                    *p = if *p == 0 { 1 } else { 0 };
                }
                FOp::Add | FOp::Sub | FOp::Mul | FOp::Rem => {
                    let p = base.add(sp - 2);
                    let b = *base.add(sp - 1);
                    let a = *p;
                    sp -= 1;
                    let r = match *op {
                        FOp::Add => a.checked_add(b)?,
                        FOp::Sub => a.checked_sub(b)?,
                        FOp::Mul => a.checked_mul(b)?,
                        FOp::Rem => if b == 0 { return None } else if a == i64::MIN && b == -1 { 0 } else { a % b },
                        _ => unreachable!(),
                    };
                    *p = r;
                }
                FOp::Eq | FOp::Ne | FOp::Lt | FOp::Le | FOp::Gt | FOp::Ge => {
                    let p = base.add(sp - 2);
                    let b = *base.add(sp - 1);
                    let a = *p;
                    sp -= 1;
                    let r = match *op {
                        FOp::Eq => a == b, FOp::Ne => a != b,
                        FOp::Lt => a < b, FOp::Le => a <= b,
                        FOp::Gt => a > b, FOp::Ge => a >= b,
                        _ => unreachable!(),
                    };
                    *p = if r { 1 } else { 0 };
                }
                FOp::And | FOp::Or => {
                    let p = base.add(sp - 2);
                    let b = *base.add(sp - 1);
                    let a = *p;
                    sp -= 1;
                    let r = if matches!(*op, FOp::And) { a != 0 && b != 0 } else { a != 0 || b != 0 };
                    *p = if r { 1 } else { 0 };
                }
            }
        }
        Some(*base as i128)
    }
}

fn eval_bool_expr(prog: &BoolExpr, vals: &[i128]) -> Option<bool> {
    eval_num_expr(prog, vals).map(|v| v != 0)
}

// ---------- native specialized shapes for interpreter hot loops ----------
#[derive(Clone, Copy)]
struct Poly2 { c2: i64, c1: i64, c0: i64 }

fn poly2_from_expr(e: &Expr, var: &str) -> Option<Poly2> {
    match e {
        Expr::Int(i) => Some(Poly2 { c2: 0, c1: 0, c0: *i }),
        Expr::Ident(n) if n == var => Some(Poly2 { c2: 0, c1: 1, c0: 0 }),
        Expr::Unary(op, x) if op == "-" => {
            let p = poly2_from_expr(x, var)?;
            Some(Poly2 { c2: p.c2.checked_neg()?, c1: p.c1.checked_neg()?, c0: p.c0.checked_neg()? })
        }
        Expr::Binary(op, a, b) if op == "+" || op == "-" => {
            let x = poly2_from_expr(a, var)?;
            let y = poly2_from_expr(b, var)?;
            if op == "+" {
                Some(Poly2 { c2: x.c2.checked_add(y.c2)?, c1: x.c1.checked_add(y.c1)?, c0: x.c0.checked_add(y.c0)? })
            } else {
                Some(Poly2 { c2: x.c2.checked_sub(y.c2)?, c1: x.c1.checked_sub(y.c1)?, c0: x.c0.checked_sub(y.c0)? })
            }
        }
        Expr::Binary(op, a, b) if op == "*" => {
            let x = poly2_from_expr(a, var)?;
            let y = poly2_from_expr(b, var)?;
            if x.c2 != 0 || y.c2 != 0 {
                if x.c2 != 0 && (y.c1 != 0 || y.c0 != 0) { return None; }
                if y.c2 != 0 && (x.c1 != 0 || x.c0 != 0) { return None; }
                return Some(Poly2 { c2: 0, c1: 0, c0: 0 });
            }
            Some(Poly2 {
                c2: x.c1.checked_mul(y.c1)?,
                c1: x.c1.checked_mul(y.c0)?.checked_add(x.c0.checked_mul(y.c1)?)?,
                c0: x.c0.checked_mul(y.c0)?,
            })
        }
        _ => None,
    }
}

#[inline(always)]
fn poly2_eval(p: &Poly2, x: i64) -> Option<i64> {
    let mut t = p.c2;
    if t != 0 { t = t.checked_mul(x)?.checked_add(p.c1)?; } else { t = p.c1; }
    t.checked_mul(x)?.checked_add(p.c0)
}

#[derive(Clone, Copy)]
enum Cmp { Eq, Ne, Lt, Le, Gt, Ge }

#[derive(Clone, Copy)]
struct SExpr { a: i64, b: i64, m: i64 }

enum Pred {
    Const(bool),
    Cmp(SExpr, SExpr, Cmp),
    And(Box<Pred>, Box<Pred>),
    Or(Box<Pred>, Box<Pred>),
    Not(Box<Pred>),
}

fn const_i64(e: &Expr) -> Option<i64> {
    match e {
        Expr::Int(i) => Some(*i),
        Expr::Unary(op, x) if op == "-" => const_i64(x)?.checked_neg(),
        _ => None,
    }
}

fn affine_from_expr(e: &Expr, var: &str) -> Option<(i64, i64)> {
    match e {
        Expr::Int(i) => Some((0, *i)),
        Expr::Ident(n) if n == var => Some((1, 0)),
        Expr::Unary(op, x) if op == "-" => {
            let (a, b) = affine_from_expr(x, var)?;
            Some((a.checked_neg()?, b.checked_neg()?))
        }
        Expr::Binary(op, x, y) if op == "+" || op == "-" => {
            let (a, b) = affine_from_expr(x, var)?;
            let (c, d) = affine_from_expr(y, var)?;
            if op == "+" { Some((a.checked_add(c)?, b.checked_add(d)?)) }
            else { Some((a.checked_sub(c)?, b.checked_sub(d)?)) }
        }
        Expr::Binary(op, x, y) if op == "*" => {
            match (affine_from_expr(x, var)?, affine_from_expr(y, var)?) {
                ((0, c), (a, b)) | ((a, b), (0, c)) => Some((a.checked_mul(c)?, b.checked_mul(c)?)),
                _ => None,
            }
        }
        _ => None,
    }
}

fn sexpr_from_expr(e: &Expr, var: &str) -> Option<SExpr> {
    match e {
        Expr::Binary(op, a, b) if op == "%" => {
            let (aa, bb) = affine_from_expr(a, var)?;
            let m = const_i64(b)?;
            if m == 0 { return None; }
            Some(SExpr { a: aa, b: bb, m })
        }
        _ => {
            let (a, b) = affine_from_expr(e, var)?;
            Some(SExpr { a, b, m: 0 })
        }
    }
}

fn pred_from_expr(e: &Expr, var: &str) -> Option<Pred> {
    match e {
        Expr::Bool(b) => Some(Pred::Const(*b)),
        Expr::Unary(op, x) if op == "!" => Some(Pred::Not(Box::new(pred_from_expr(x, var)?))),
        Expr::Binary(op, a, b) if op == "&&" || op == "||" => {
            let pa = pred_from_expr(a, var)?;
            let pb = pred_from_expr(b, var)?;
            Some(if op == "&&" { Pred::And(Box::new(pa), Box::new(pb)) } else { Pred::Or(Box::new(pa), Box::new(pb)) })
        }
        Expr::Binary(op, a, b) if matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=") => {
            let c = match op.as_str() {
                "==" => Cmp::Eq, "!=" => Cmp::Ne, "<" => Cmp::Lt, "<=" => Cmp::Le, ">" => Cmp::Gt, ">=" => Cmp::Ge,
                _ => unreachable!(),
            };
            Some(Pred::Cmp(sexpr_from_expr(a, var)?, sexpr_from_expr(b, var)?, c))
        }
        _ => None,
    }
}

#[inline(always)]
fn sexpr_eval(s: &SExpr, x: i64) -> Option<i64> {
    let mut v = s.a.checked_mul(x)?.checked_add(s.b)?;
    if s.m != 0 { v = v.checked_rem(s.m)?; }
    Some(v)
}

#[inline(always)]
fn pred_eval(p: &Pred, x: i64) -> Option<bool> {
    match p {
        Pred::Const(b) => Some(*b),
        Pred::Not(q) => Some(!pred_eval(q, x)?),
        Pred::And(a, b) => Some(pred_eval(a, x)? && pred_eval(b, x)?),
        Pred::Or(a, b) => Some(pred_eval(a, x)? || pred_eval(b, x)?),
        Pred::Cmp(a, b, op) => {
            let av = sexpr_eval(a, x)?;
            let bv = sexpr_eval(b, x)?;
            Some(match op { Cmp::Eq => av == bv, Cmp::Ne => av != bv, Cmp::Lt => av < bv, Cmp::Le => av <= bv, Cmp::Gt => av > bv, Cmp::Ge => av >= bv })
        }
    }
}

fn fold_rhs_poly(body: &Expr, acc: &str, var: &str) -> Option<(Poly2, bool)> {
    if let Expr::Binary(op, a, b) = body {
        if let Expr::Ident(n) = &**a {
            if n == acc && (op == "+" || op == "-") {
                return Some((poly2_from_expr(b, var)?, op == "+"));
            }
        }
        if op == "+" {
            if let Expr::Ident(n) = &**b {
                if n == acc { return Some((poly2_from_expr(a, var)?, true)); }
            }
        }
    }
    None
}

#[derive(Clone, Copy)]
enum FpOp { Param(u8), Num(f64), Neg, Add, Sub, Mul, Div, Rem }

fn f_is_int_expr(e: &Expr, params: &[String], is_float: &[bool]) -> bool {
    match e {
        Expr::Int(_) => true,
        Expr::Ident(n) => params.iter().position(|p| p == n).map(|i| !is_float[i]).unwrap_or(false),
        Expr::Unary(op, x) if op == "-" => f_is_int_expr(x, params, is_float),
        Expr::Binary(op, a, b) if matches!(op.as_str(), "+" | "-" | "*" | "%") =>
            f_is_int_expr(a, params, is_float) && f_is_int_expr(b, params, is_float),
        _ => false,
    }
}

fn f_is_int_leaf(e: &Expr, params: &[String], is_float: &[bool]) -> bool {
    match e {
        Expr::Int(_) => true,
        Expr::Ident(n) => params.iter().position(|p| p == n).map(|i| !is_float[i]).unwrap_or(false),
        Expr::Unary(op, x) if op == "-" => f_is_int_leaf(x, params, is_float),
        _ => false,
    }
}

fn f_has_float(e: &Expr, params: &[String], is_float: &[bool]) -> bool {
    match e {
        Expr::Num(_) => true,
        Expr::Ident(n) => params.iter().position(|p| p == n).map(|i| is_float[i]).unwrap_or(false),
        Expr::Unary(_, x) => f_has_float(x, params, is_float),
        Expr::Binary(_, a, b) => f_has_float(a, params, is_float) || f_has_float(b, params, is_float),
        _ => false,
    }
}

fn f_compile_into(e: &Expr, params: &[String], is_float: &[bool], out: &mut Vec<FpOp>) -> Option<()> {
    match e {
        Expr::Int(i) => out.push(FpOp::Num(*i as f64)),
        Expr::Num(n) => out.push(FpOp::Num(*n)),
        Expr::Ident(n) => {
            let idx = params.iter().position(|p| p == n)?;
            if idx > 255 { return None; }
            out.push(FpOp::Param(idx as u8));
        }
        Expr::Unary(op, x) if op == "-" => { f_compile_into(x, params, is_float, out)?; out.push(FpOp::Neg); }
        Expr::Binary(op, a, b) => {
            if f_is_int_expr(a, params, is_float) && !f_is_int_leaf(a, params, is_float) { return None; }
            if f_is_int_expr(b, params, is_float) && !f_is_int_leaf(b, params, is_float) { return None; }
            let inst = match op.as_str() {
                "+" => FpOp::Add, "-" => FpOp::Sub, "*" => FpOp::Mul, "/" => FpOp::Div, "%" => FpOp::Rem,
                _ => return None,
            };
            f_compile_into(a, params, is_float, out)?;
            f_compile_into(b, params, is_float, out)?;
            out.push(inst);
        }
        _ => return None,
    }
    Some(())
}

fn parse_float_expr(e: &Expr, params: &[String], is_float: &[bool]) -> Option<Vec<FpOp>> {
    if !f_has_float(e, params, is_float) { return None; }
    if f_is_int_expr(e, params, is_float) { return None; }
    let mut out = Vec::new();
    f_compile_into(e, params, is_float, &mut out)?;
    if out.len() > 256 { return None; }
    Some(out)
}

fn float_prog_simple_unary_map(prog: &[FpOp]) -> Option<(u8, f64)> {
    // returns (op 0=+ 1=- 2=* 3=/ 4=%, c); pattern [Param(0), Num(c), op] or [Param(0)] identity
    match prog {
        [FpOp::Param(0)] => Some((0, 0.0)),
        [FpOp::Param(0), FpOp::Num(c), op] => {
            let k = match op { FpOp::Add => 0, FpOp::Sub => 1, FpOp::Mul => 2, FpOp::Div => 3, FpOp::Rem => 4, _ => return None };
            if (k == 3 || k == 4) && *c == 0.0 { return None; }
            Some((k, *c))
        }
        _ => None,
    }
}

fn float_prog_simple_binop(prog: &[FpOp]) -> Option<(u8, bool)> {
    // returns (op, reversed) for [Param(a), Param(b), op]
    match prog {
        [FpOp::Param(0), FpOp::Param(1), op] => {
            let k = match op { FpOp::Add => 0, FpOp::Sub => 1, FpOp::Mul => 2, FpOp::Div => 3, FpOp::Rem => 4, _ => return None };
            Some((k, false))
        }
        _ => None,
    }
}

#[inline(always)]
fn eval_float_expr(prog: &[FpOp], vals: &[f64]) -> Option<f64> {
    let mut st = [0.0f64; 16];
    let mut sp: usize = 0;
    unsafe {
        let base = st.as_mut_ptr();
        for op in prog {
            match *op {
                FpOp::Param(i) => {
                    if (i as usize) >= vals.len() { return None; }
                    *base.add(sp) = *vals.get_unchecked(i as usize);
                    sp += 1;
                }
                FpOp::Num(c) => { *base.add(sp) = c; sp += 1; }
                FpOp::Neg => { let p = base.add(sp - 1); *p = -*p; }
                FpOp::Add | FpOp::Sub | FpOp::Mul | FpOp::Div | FpOp::Rem => {
                    if sp < 2 { return None; }
                    let b = *base.add(sp - 1);
                    let a = *base.add(sp - 2);
                    sp -= 1;
                    *base.add(sp - 1) = match *op {
                        FpOp::Add => a + b,
                        FpOp::Sub => a - b,
                        FpOp::Mul => a * b,
                        FpOp::Div => { if b == 0.0 { return None; } a / b }
                        FpOp::Rem => { if b == 0.0 { return None; } a % b }
                        _ => unreachable!(),
                    };
                }
            }
        }
    }
    if sp == 1 { Some(st[0]) } else { None }
}

fn map_poly_iter<I: Iterator<Item = i64>>(it: I, p: Poly2, cap: usize) -> Option<Vec<i64>> {
    let mut out = Vec::with_capacity(cap);
    for x in it { out.push(poly2_eval(&p, x)?); }
    Some(out)
}

fn filter_pred_iter<I: Iterator<Item = i64>>(it: I, pred: &Pred) -> Option<Vec<i64>> {
    let mut out = Vec::new();
    for x in it { if pred_eval(pred, x)? { out.push(x); } }
    Some(out)
}

fn fold_poly_iter<I: Iterator<Item = i64>>(it: I, start: i64, p: Poly2, plus: bool) -> Option<i64> {
    let mut acc = start;
    for x in it {
        let v = poly2_eval(&p, x)?;
        acc = if plus { acc.checked_add(v)? } else { acc.checked_sub(v)? };
    }
    Some(acc)
}

fn try_fast_map_num(xs: &[Value], ne: &NumExpr) -> Option<Vec<Value>> {
    let mut out = Vec::with_capacity(xs.len());
    for x in xs.iter() {
        let iv = {
    let __v = x;
    '__m: {
        if let Some(i) = __v.as_int() { break '__m i as i128; }
        return None;
    }
};
        let v = eval_num_expr(ne, &[iv])?;
        out.push(Value::Int(v as i64));
    }
    Some(out)
}

fn try_fast_filter_bool(xs: &[Value], be: &BoolExpr) -> Option<Vec<Value>> {
    let mut out = Vec::new();
    for x in xs.iter() {
        let iv = {
    let __v = x;
    '__m: {
        if let Some(i) = __v.as_int() { break '__m i as i128; }
        return None;
    }
};
        if eval_bool_expr(be, &[iv])? { out.push(x.clone()); }
    }
    Some(out)
}

fn try_fast_pred_bool(xs: &[Value], be: &BoolExpr) -> Option<Vec<bool>> {
    let mut out = Vec::with_capacity(xs.len());
    for x in xs.iter() {
        let iv = {
    let __v = x;
    '__m: {
        if let Some(i) = __v.as_int() { break '__m i as i128; }
        return None;
    }
};
        out.push(eval_bool_expr(be, &[iv])?);
    }
    Some(out)
}

/// Recognize `fn(acc, item) => acc <op> item` (either operand order for commutative ops).
fn simple_binop(body: &Expr, acc_param: &str, item_param: &str) -> Option<&'static str> {
    if let Expr::Binary(op, a, b) = body {
        let (an, bn) = match (&**a, &**b) {
            (Expr::Ident(x), Expr::Ident(y)) => (x.as_str(), y.as_str()),
            _ => return None,
        };
        let same_order = an == acc_param && bn == item_param;
        let swapped = an == item_param && bn == acc_param;
        return match (op.as_str(), same_order, swapped) {
            ("+", true, _) | ("+", _, true) => Some("+"),
            ("*", true, _) | ("*", _, true) => Some("*"),
            ("-", true, false) => Some("-"),
            ("/", true, false) => Some("/"),
            ("%", true, false) => Some("%"),
            _ => None,
        };
    }
    None
}

fn try_int_list_builtin(name: &str, args: &[Value], node: &str, _holes: &HashMap<String, Value>) -> Option<Result<Value, AilError>> {
    let xs = args.first()?.as_ints()?;
    match name {
        "len" => { if args.len() != 1 { return None; } Some(Ok(Value::Int(xs.len() as i64))) }
        "get" => {
            if args.len() != 2 { return None; }
            let n = if let Some(i) = args[1].as_int() { Some(i as f64) } else { args[1].as_num() };
            if let Some(n) = n {
                let idx = n as isize;
                if idx < 0 || idx as usize >= xs.len() { Some(Ok(Value::Nil)) } else { Some(Ok(Value::Int(xs[idx as usize]))) }
            } else {
                Some(Err(err("E_TYPE", "get: cannot index list", node)))
            }
        }
        "has" => {
            if args.len() != 2 { return None; }
            let idx = if let Some(i) = args[1].as_int() { Some(i) } else { args[1].as_num().map(|n| n as i64) };
            if let Some(idx) = idx {
                Some(Ok(Value::Bool(idx >= 0 && (idx as usize) < xs.len())))
            } else {
                Some(Err(err("E_TYPE", "has: cannot test list", node)))
            }
        }
        "sum" => {
            if args.len() != 1 { return None; }
            let mut total: i128 = 0;
            for x in xs.iter() { total += *x as i128; }
            Some(Ok(int_or_num(total)))
        }
        "min" | "max" => {
            if args.len() != 1 { return None; }
            if xs.is_empty() { return Some(Err(err("E_TYPE", format!("{name}: empty list"), node))); }
            let mut best = xs[0];
            for x in xs.iter().skip(1) { if (name == "min" && *x < best) || (name == "max" && *x > best) { best = *x; } }
            Some(Ok(Value::Int(best)))
        }
        "values" => { if args.len() == 1 { Some(Ok(Value::Ints(xs.clone()))) } else { None } }
        "json" => { if args.len() == 1 { Some(Ok(Value::str(match args[0].to_json() { Ok(s) => s, Err(e) => return Some(Err(err("E_TYPE", e, node))) }))) } else { None } }
        "str" => { if args.len() == 1 { Some(Ok(Value::str(args[0].display()))) } else { None } }
        "type" => { if args.len() == 1 { Some(Ok(Value::str("list"))) } else { None } }
        "print" => { if args.len() == 1 { println!("{}", args[0].display()); Some(Ok(Value::Nil)) } else { None } }
        "map" => {
            if args.len() != 2 { return None; }
            let l = {
    let __v = &args[1];
    '__m: {
        if let Some(l) = __v.as_lambda() { if l.params.len() == 1 && l.locals.is_empty() { break '__m l; } }
        return None;
    }
};
            if let Some(p) = poly2_from_expr(&l.body, &l.params[0]) {
                let out = map_poly_iter(xs.iter().copied(), p, xs.len())?;
                return Some(Ok(Value::ints(out)));
            }
            let ne = parse_num_expr(&l.body, &l.params)?;
            let mut out: Vec<i64> = Vec::with_capacity(xs.len());
            for x in xs.iter() {
                let v = eval_num_expr(&ne, &[*x as i128])?;
                out.push(v as i64);
            }
            Some(Ok(Value::ints(out)))
        }
        "filter" => {
            if args.len() != 2 { return None; }
            let l = {
    let __v = &args[1];
    '__m: {
        if let Some(l) = __v.as_lambda() { if l.params.len() == 1 && l.locals.is_empty() { break '__m l; } }
        return None;
    }
};
            if let Some(pr) = pred_from_expr(&l.body, &l.params[0]) {
                let out = filter_pred_iter(xs.iter().copied(), &pr)?;
                return Some(Ok(Value::ints(out)));
            }
            let be = parse_bool_expr(&l.body, &l.params)?;
            let mut out: Vec<i64> = Vec::new();
            for x in xs.iter() { if eval_bool_expr(&be, &[*x as i128])? { out.push(*x); } }
            Some(Ok(Value::ints(out)))
        }
        "fold" => {
            if args.len() != 3 { return None; }
            let start = {
    let __v = &args[1];
    '__m: {
        if let Some(i) = __v.as_int() { break '__m i; }
        return None;
    }
};
            let l = {
    let __v = &args[2];
    '__m: {
        if let Some(l) = __v.as_lambda() { if l.params.len() == 2 && l.locals.is_empty() { break '__m l; } }
        return None;
    }
};
            if let Some((p, plus)) = fold_rhs_poly(&l.body, &l.params[0], &l.params[1]) {
                let r = fold_poly_iter(xs.iter().copied(), start, p, plus)?;
                return Some(Ok(Value::Int(r)));
            }
            let ne = parse_num_expr(&l.body, &l.params)?;
            let mut acc = start as i128;
            for x in xs.iter() { acc = eval_num_expr(&ne, &[acc, *x as i128])?; }
            Some(Ok(Value::Int(acc as i64)))
        }
        "all" | "any" => {
            if args.len() != 2 { return None; }
            let l = {
    let __v = &args[1];
    '__m: {
        if let Some(l) = __v.as_lambda() { if l.params.len() == 1 && l.locals.is_empty() { break '__m l; } }
        return None;
    }
};
            if let Some(pr) = pred_from_expr(&l.body, &l.params[0]) {
                if name == "all" {
                    for x in xs.iter() { if !pred_eval(&pr, *x)? { return Some(Ok(Value::Bool(false))); } }
                    return Some(Ok(Value::Bool(true)));
                } else {
                    for x in xs.iter() { if pred_eval(&pr, *x)? { return Some(Ok(Value::Bool(true))); } }
                    return Some(Ok(Value::Bool(false)));
                }
            }
            let be = parse_bool_expr(&l.body, &l.params)?;
            if name == "all" {
                for x in xs.iter() { if !eval_bool_expr(&be, &[*x as i128])? { return Some(Ok(Value::Bool(false))); } }
                Some(Ok(Value::Bool(true)))
            } else {
                for x in xs.iter() { if eval_bool_expr(&be, &[*x as i128])? { return Some(Ok(Value::Bool(true))); } }
                Some(Ok(Value::Bool(false)))
            }
        }
        "find" => {
            if args.len() != 2 { return None; }
            let l = {
    let __v = &args[1];
    '__m: {
        if let Some(l) = __v.as_lambda() { if l.params.len() == 1 && l.locals.is_empty() { break '__m l; } }
        return None;
    }
};
            if let Some(pr) = pred_from_expr(&l.body, &l.params[0]) {
                for x in xs.iter() { if pred_eval(&pr, *x)? { return Some(Ok(Value::Int(*x))); } }
                return Some(Ok(Value::Nil));
            }
            let be = parse_bool_expr(&l.body, &l.params)?;
            for x in xs.iter() { if eval_bool_expr(&be, &[*x as i128])? { return Some(Ok(Value::Int(*x))); } }
            Some(Ok(Value::Nil))
        }
        "find_index" => {
            if args.len() != 2 { return None; }
            let l = {
    let __v = &args[1];
    '__m: {
        if let Some(l) = __v.as_lambda() { if l.params.len() == 1 && l.locals.is_empty() { break '__m l; } }
        return None;
    }
};
            if let Some(pr) = pred_from_expr(&l.body, &l.params[0]) {
                for (i, x) in xs.iter().enumerate() { if pred_eval(&pr, *x)? { return Some(Ok(Value::Int(i as i64))); } }
                return Some(Ok(Value::Int(-1)));
            }
            let be = parse_bool_expr(&l.body, &l.params)?;
            for (i, x) in xs.iter().enumerate() { if eval_bool_expr(&be, &[*x as i128])? { return Some(Ok(Value::Int(i as i64))); } }
            Some(Ok(Value::Int(-1)))
        }
        _ => None,
    }
}

fn try_str_list_builtin(name: &str, args: &[Value], node: &str, _holes: &HashMap<String, Value>) -> Option<Result<Value, AilError>> {
    let xs = args.first()?.as_strs()?;
    match name {
        "len" => { if args.len() != 1 { return None; } Some(Ok(Value::Int(xs.len() as i64))) }
        "get" => {
            if args.len() != 2 { return None; }
            let n = if let Some(i) = args[1].as_int() { Some(i as f64) } else { args[1].as_num() };
            if let Some(n) = n {
                let idx = n as isize;
                if idx < 0 || idx as usize >= xs.len() { Some(Ok(Value::Nil)) } else { Some(Ok(Value::str(xs.get_str(idx as usize)))) }
            } else {
                Some(Err(err("E_TYPE", "get: cannot index list", node)))
            }
        }
        "has" => {
            if args.len() != 2 { return None; }
            if let Some(i) = args[1].as_int() {
                Some(Ok(Value::Bool(i >= 0 && (i as usize) < xs.len())))
            } else if let Some(n) = args[1].as_num() {
                Some(Ok(Value::Bool(n >= 0.0 && (n as usize) < xs.len())))
            } else {
                Some(Err(err("E_TYPE", "has: cannot test list", node)))
            }
        }
        "values" => { if args.len() == 1 { Some(Ok(Value::Strs(xs.clone()))) } else { None } }
        "json" => { if args.len() == 1 { Some(Ok(Value::str(match args[0].to_json() { Ok(s) => s, Err(e) => return Some(Err(err("E_TYPE", e, node))) }))) } else { None } }
        "str" => { if args.len() == 1 { Some(Ok(Value::str(args[0].display()))) } else { None } }
        "type" => { if args.len() == 1 { Some(Ok(Value::str("list"))) } else { None } }
        "print" => { if args.len() == 1 { println!("{}", args[0].display()); Some(Ok(Value::Nil)) } else { None } }
        _ => None,
    }
}

fn try_float_list_builtin(name: &str, args: &[Value], node: &str, _holes: &HashMap<String, Value>) -> Option<Result<Value, AilError>> {
    let xs = args.first()?.as_floats()?;
    match name {
        "len" => { if args.len() != 1 { return None; } Some(Ok(Value::Int(xs.len() as i64))) }
        "get" => {
            if args.len() != 2 { return None; }
            let n = if let Some(i) = args[1].as_int() { Some(i as f64) } else { args[1].as_num() };
            if let Some(n) = n {
                let idx = n as isize;
                if idx < 0 || idx as usize >= xs.len() { Some(Ok(Value::Nil)) } else { Some(Ok(Value::Num(xs[idx as usize]))) }
            } else { Some(Err(err("E_TYPE", "get: cannot index list", node))) }
        }
        "has" => {
            if args.len() != 2 { return None; }
            let idx = if let Some(i) = args[1].as_int() { Some(i) } else { args[1].as_num().map(|n| n as i64) };
            if let Some(idx) = idx { Some(Ok(Value::Bool(idx >= 0 && (idx as usize) < xs.len()))) }
            else { Some(Err(err("E_TYPE", "has: cannot test list", node))) }
        }
        "sum" => {
            if args.len() != 1 { return None; }
            let mut t = 0.0f64;
            for x in xs.iter() { t += *x; }
            Some(Ok(Value::Num(t)))
        }
        "min" | "max" => {
            if args.len() != 1 { return None; }
            if xs.is_empty() { return Some(Err(err("E_TYPE", format!("{name}: empty list"), node))); }
            let mut best = xs[0];
            for x in xs.iter().skip(1) { if (name == "min" && *x < best) || (name == "max" && *x > best) { best = *x; } }
            Some(Ok(Value::Num(best)))
        }
        "values" => { if args.len() == 1 { Some(Ok(Value::Floats(xs))) } else { None } }
        "json" => { if args.len() == 1 { Some(Ok(Value::str(match args[0].to_json() { Ok(s) => s, Err(e) => return Some(Err(err("E_TYPE", e, node))) }))) } else { None } }
        "str" => { if args.len() == 1 { Some(Ok(Value::str(args[0].display()))) } else { None } }
        "type" => { if args.len() == 1 { Some(Ok(Value::str("list"))) } else { None } }
        "print" => { if args.len() == 1 { println!("{}", args[0].display()); Some(Ok(Value::Nil)) } else { None } }
        "map" => {
            if args.len() != 2 { return None; }
            let l = args[1].as_lambda()?;
            if !(l.params.len() == 1 && l.locals.is_empty()) { return None; }
            let fp = parse_float_expr(&l.body, &l.params, &[true])?;
            let mut out: Vec<f64> = Vec::with_capacity(xs.len());
            if let Some((op, c)) = float_prog_simple_unary_map(&fp) {
                match op {
                    0 if c == 0.0 => { for x in xs.iter() { out.push(*x); } }
                    0 => { for x in xs.iter() { out.push(*x + c); } }
                    1 => { for x in xs.iter() { out.push(*x - c); } }
                    2 => { for x in xs.iter() { out.push(*x * c); } }
                    3 => { for x in xs.iter() { out.push(*x / c); } }
                    _ => { for x in xs.iter() { out.push(*x % c); } }
                }
                return Some(Ok(Value::floats(out)));
            }
            for x in xs.iter() { out.push(eval_float_expr(&fp, &[*x])?); }
            Some(Ok(Value::floats(out)))
        }
        "fold" => {
            if args.len() != 3 { return None; }
            let start = if let Some(n) = args[1].as_num() { n } else if let Some(i) = args[1].as_int() { i as f64 } else { return None };
            let l = args[2].as_lambda()?;
            if !(l.params.len() == 2 && l.locals.is_empty()) { return None; }
            let fp = parse_float_expr(&l.body, &l.params, &[true, true])?;
            let mut acc = start;
            if let Some((op, _rev)) = float_prog_simple_binop(&fp) {
                match op {
                    0 => { for x in xs.iter() { acc += *x; } }
                    1 => { for x in xs.iter() { acc -= *x; } }
                    2 => { for x in xs.iter() { acc *= *x; } }
                    3 => { for x in xs.iter() { if *x == 0.0 { return None; } acc /= *x; } }
                    _ => { for x in xs.iter() { if *x == 0.0 { return None; } acc %= *x; } }
                }
                return Some(Ok(Value::Num(acc)));
            }
            for x in xs.iter() { acc = eval_float_expr(&fp, &[acc, *x])?; }
            Some(Ok(Value::Num(acc)))
        }
        _ => None,
    }
}

fn try_matrix_builtin(name: &str, args: &[Value], node: &str) -> Option<Result<Value, AilError>> {
    let mx = args.first()?.as_matrix()?;
    match name {
        "len" => { if args.len() != 1 { return None; } Some(Ok(Value::Int(mx.nrows() as i64))) }
        "get" => {
            if args.len() != 2 { return None; }
            let n = if let Some(i) = args[1].as_int() { Some(i as f64) } else { args[1].as_num() };
            if let Some(n) = n {
                let idx = n as isize;
                if idx < 0 || idx >= mx.nrows() as isize { Some(Ok(Value::Nil)) } else { Some(Ok(mx.row_value(idx as usize))) }
            } else { Some(Err(err("E_TYPE", "get: cannot index list", node))) }
        }
        "has" => {
            if args.len() != 2 { return None; }
            let idx = if let Some(i) = args[1].as_int() { Some(i) } else { args[1].as_num().map(|n| n as i64) };
            if let Some(idx) = idx { Some(Ok(Value::Bool(idx >= 0 && (idx as usize) < mx.nrows()))) }
            else { Some(Err(err("E_TYPE", "has: cannot test list", node))) }
        }
        "values" => { if args.len() == 1 { Some(Ok(Value::Matrix(mx))) } else { None } }
        "json" => { if args.len() == 1 { Some(Ok(Value::str(match args[0].to_json() { Ok(s) => s, Err(e) => return Some(Err(err("E_TYPE", e, node))) }))) } else { None } }
        "str" => { if args.len() == 1 { Some(Ok(Value::str(args[0].display()))) } else { None } }
        "type" => { if args.len() == 1 { Some(Ok(Value::str("list"))) } else { None } }
        "print" => { if args.len() == 1 { println!("{}", args[0].display()); Some(Ok(Value::Nil)) } else { None } }
        _ => None,
    }
}

fn try_recs_builtin(name: &str, args: &[Value], node: &str) -> Option<Result<Value, AilError>> {
    let r = args.first()?.as_recs()?;
    match name {
        "len" => { if args.len() != 1 { return None; } Some(Ok(Value::Int(r.nrows() as i64))) }
        "get" => {
            if args.len() != 2 { return None; }
            let n = if let Some(i) = args[1].as_int() { Some(i as f64) } else { args[1].as_num() };
            if let Some(n) = n {
                let idx = n as isize;
                if idx < 0 || idx >= r.nrows() as isize { Some(Ok(Value::Nil)) }
                else { let i = idx as usize; let nc = r.ncols; Some(Ok(Value::recs_row_value(&r.keys, &r.flat[i * nc..i * nc + nc]))) }
            } else { Some(Err(err("E_TYPE", "get: cannot index list", node))) }
        }
        "has" => {
            if args.len() != 2 { return None; }
            let idx = if let Some(i) = args[1].as_int() { Some(i) } else { args[1].as_num().map(|n| n as i64) };
            if let Some(idx) = idx { Some(Ok(Value::Bool(idx >= 0 && (idx as usize) < r.nrows()))) }
            else { Some(Err(err("E_TYPE", "has: cannot test list", node))) }
        }
        "values" => { if args.len() == 1 { Some(Ok(Value::Recs(r))) } else { None } }
        "json" => { if args.len() == 1 { Some(Ok(Value::str(match args[0].to_json() { Ok(s) => s, Err(e) => return Some(Err(err("E_TYPE", e, node))) }))) } else { None } }
        "str" => { if args.len() == 1 { Some(Ok(Value::str(args[0].display()))) } else { None } }
        "type" => { if args.len() == 1 { Some(Ok(Value::str("list"))) } else { None } }
        "print" => { if args.len() == 1 { println!("{}", args[0].display()); Some(Ok(Value::Nil)) } else { None } }
        "fold" => {
            if args.len() != 3 { return None; }
            let f = args[2].as_lambda()?;
            if f.params.len() != 2 || !f.locals.is_empty() { return None; }
            let (acc_p, row_p) = (f.params[0].as_str(), f.params[1].as_str());
            let field_of = |e: &Expr| -> Option<String> {
                match e {
                    Expr::Index(b, i) => match (&**b, &**i) {
                        (Expr::Ident(n), Expr::Str(k)) if n == row_p => Some(k.clone()),
                        _ => None,
                    },
                    _ => None,
                }
            };
            let (op, field) = match &f.body {
                Expr::Binary(op, a, b) => {
                    let a_acc = matches!(&**a, Expr::Ident(n) if n == acc_p);
                    let b_acc = matches!(&**b, Expr::Ident(n) if n == acc_p);
                    if a_acc { (op.as_str(), field_of(b)?) }
                    else if b_acc && (op == "+" || op == "*") { (op.as_str(), field_of(a)?) }
                    else { return None; }
                }
                _ => return None,
            };
            let col = r.keys.iter().position(|k| k.as_str() == field)?;
            let ncols = r.ncols;
            let mut acc: i128 = match args[1].as_int() { Some(v) => v as i128, None => return None };
            for i in 0..r.nrows() {
                let v = match r.flat[i * ncols + col].as_int() { Some(v) => v as i128, None => return None };
                acc = match op {
                    "+" => acc + v,
                    "-" => acc - v,
                    "*" => acc * v,
                    "/" => { if v == 0 { return None; } if acc % v != 0 { return None; } acc / v }
                    "%" => { if v == 0 { return None; } acc % v }
                    _ => return None,
                };
                if acc < i64::MIN as i128 || acc > i64::MAX as i128 { return None; }
            }
            Some(Ok(Value::Int(acc as i64)))
        }
        _ => None,
    }
}

fn try_bytes_builtin(name: &str, args: &[Value], node: &str) -> Option<Result<Value, AilError>> {
    let bs = args.first()?.as_bytes_ref()?;
    match name {
        "len" => { if args.len() != 1 { return None; } Some(Ok(Value::Int(bs.len() as i64))) }
        "get" => {
            if args.len() != 2 { return None; }
            let n = if let Some(i) = args[1].as_int() { Some(i as f64) } else { args[1].as_num() };
            if let Some(n) = n {
                let idx = n as isize;
                if idx < 0 || idx as usize >= bs.len() { Some(Ok(Value::Nil)) } else { Some(Ok(Value::Int(bs[idx as usize] as i64))) }
            } else { Some(Err(err("E_TYPE", "get: cannot index bytes", node))) }
        }
        "has" => {
            if args.len() != 2 { return None; }
            let idx = if let Some(i) = args[1].as_int() { Some(i) } else { args[1].as_num().map(|n| n as i64) };
            if let Some(idx) = idx { Some(Ok(Value::Bool(idx >= 0 && (idx as usize) < bs.len()))) }
            else { Some(Err(err("E_TYPE", "has: cannot test bytes", node))) }
        }
        "values" => { if args.len() == 1 { Some(Ok(args[0].clone())) } else { None } }
        "json" => { if args.len() == 1 { Some(Ok(Value::str(match args[0].to_json() { Ok(s) => s, Err(e) => return Some(Err(err("E_TYPE", e, node))) }))) } else { None } }
        "str" => { if args.len() == 1 { Some(Ok(Value::str(args[0].display()))) } else { None } }
        "type" => { if args.len() == 1 { Some(Ok(Value::str("bytes"))) } else { None } }
        "print" => { if args.len() == 1 { println!("{}", args[0].display()); Some(Ok(Value::Nil)) } else { None } }
        _ => None,
    }
}

// ---------- interpreter fast loop_while: fixed-width int/bool state in registers ----------
// Mirrors the AOT `loop_while` register fast path: pure-int / bool cond+body lambdas over a
// scalar or fixed-length (<=8) int tuple state run as a small stack program with no lambda
// calls, no per-iteration state list and no BTreeMap pattern matching. Unsupported shapes
// (builtin calls, list/map patterns, typed binds, overflow, non-int init) return None and the
// generic loop runs from scratch — the fast path is side-effect free, so fallback is exact.

#[derive(Clone, Copy, PartialEq, Eq)]
enum LfKind { Int, Bool }

#[derive(Clone, Copy)]
enum LOp {
    Const(i128),
    Val(u8),
    Scr(u8),
    PutScr(u8),
    Neg, Not,
    Add, Sub, Mul, Rem,
    Eq, Ne, Lt, Le, Gt, Ge,
    And, Or,
    JmpZ(u32),
    Jmp(u32),
    Fail,
}

struct LfComp<'a> {
    param: &'a str,
    param_kind: LfKind,
    scalar: bool,
    state_n: usize,
    base: usize,
    lam: &'a crate::value::Lambda,
    frame: Vec<(&'a str, Value)>,
    outer: Vec<(String, i128, LfKind)>,
    scratch: u32,
}

fn lf_chk(k: LfKind, want: Option<LfKind>) -> Option<LfKind> {
    match want { Some(w) if w != k => None, _ => Some(k) }
}

fn lf_resolve_outer(c: &mut LfComp, name: &str, ops: &mut Vec<LOp>, want: Option<LfKind>) -> Option<LfKind> {
    if let Some(idx) = c.outer.iter().position(|(k, _, _)| k == name) {
        let kind = c.outer[idx].2;
        lf_chk(kind, want)?;
        let slot = c.base + idx;
        if slot > 250 { return None; }
        ops.push(LOp::Val(slot as u8));
        return Some(kind);
    }
    let v = lookup(name, &c.lam.globals, &c.frame)?.clone();
    let (raw, kind) = if let Some(i) = v.as_int() { (i as i128, LfKind::Int) }
        else if let Some(b) = v.as_bool() { (if b { 1 } else { 0 }, LfKind::Bool) }
        else { return None; };
    lf_chk(kind, want)?;
    let slot = c.base + c.outer.len();
    if slot > 250 { return None; }
    c.outer.push((name.to_string(), raw, kind));
    ops.push(LOp::Val(slot as u8));
    Some(kind)
}

fn lf_compile(c: &mut LfComp, e: &Expr, ops: &mut Vec<LOp>, binds: &mut Vec<(String, u32, LfKind)>, want: Option<LfKind>) -> Option<LfKind> {
    match e {
        Expr::Int(i) => { lf_chk(LfKind::Int, want)?; ops.push(LOp::Const(*i as i128)); Some(LfKind::Int) }
        Expr::Bool(b) => { lf_chk(LfKind::Bool, want)?; ops.push(LOp::Const(if *b { 1 } else { 0 })); Some(LfKind::Bool) }
        Expr::Ident(n) => {
            if let Some((_, slot, k)) = binds.iter().rev().find(|(nm, _, _)| nm == n).cloned() {
                lf_chk(k, want)?;
                ops.push(LOp::Scr(slot as u8));
                return Some(k);
            }
            if n == c.param {
                if c.scalar {
                    lf_chk(c.param_kind, want)?;
                    ops.push(LOp::Val(0));
                    return Some(c.param_kind);
                }
                return None;
            }
            if is_builtin(n) { return None; }
            lf_resolve_outer(c, n, ops, want)
        }
        Expr::Index(base, idx) => {
            if c.scalar { return None; }
            if let (Expr::Ident(bn), Expr::Int(k)) = (&**base, &**idx) {
                if bn == c.param && *k >= 0 && (*k as usize) < c.state_n {
                    lf_chk(LfKind::Int, want)?;
                    ops.push(LOp::Val(*k as u8));
                    return Some(LfKind::Int);
                }
            }
            None
        }
        Expr::Unary(op, x) if op == "-" => {
            lf_chk(LfKind::Int, want)?;
            lf_compile(c, x, ops, binds, Some(LfKind::Int))?;
            ops.push(LOp::Neg);
            Some(LfKind::Int)
        }
        Expr::Unary(op, x) if op == "!" => {
            lf_chk(LfKind::Bool, want)?;
            lf_compile(c, x, ops, binds, Some(LfKind::Bool))?;
            ops.push(LOp::Not);
            Some(LfKind::Bool)
        }
        Expr::Binary(op, a, b) => match op.as_str() {
            "+" | "-" | "*" | "%" => {
                lf_chk(LfKind::Int, want)?;
                lf_compile(c, a, ops, binds, Some(LfKind::Int))?;
                lf_compile(c, b, ops, binds, Some(LfKind::Int))?;
                ops.push(match op.as_str() { "+" => LOp::Add, "-" => LOp::Sub, "*" => LOp::Mul, _ => LOp::Rem });
                Some(LfKind::Int)
            }
            "&&" | "||" => {
                lf_chk(LfKind::Bool, want)?;
                lf_compile(c, a, ops, binds, Some(LfKind::Bool))?;
                lf_compile(c, b, ops, binds, Some(LfKind::Bool))?;
                ops.push(if op == "&&" { LOp::And } else { LOp::Or });
                Some(LfKind::Bool)
            }
            "==" | "!=" | "<" | "<=" | ">" | ">=" => {
                lf_chk(LfKind::Bool, want)?;
                let ka = lf_compile(c, a, ops, binds, None)?;
                lf_compile(c, b, ops, binds, Some(ka))?;
                if ka == LfKind::Bool && !(op == "==" || op == "!=") { return None; }
                ops.push(match op.as_str() {
                    "==" => LOp::Eq, "!=" => LOp::Ne, "<" => LOp::Lt, "<=" => LOp::Le, ">" => LOp::Gt, _ => LOp::Ge,
                });
                Some(LfKind::Bool)
            }
            _ => None,
        },
        Expr::When { subject, arms } => {
            let sk = lf_compile(c, subject, ops, binds, None)?;
            let s = c.scratch;
            if s >= 16 { return None; }
            c.scratch += 1;
            ops.push(LOp::PutScr(s as u8));
            let mut end_jmps: Vec<usize> = Vec::new();
            let mut arm_kind: Option<LfKind> = None;
            for arm in arms {
                let bind_len = binds.len();
                let mut next_jmps: Vec<usize> = Vec::new();
                match &arm.pattern {
                    Pattern::Wild => {}
                    Pattern::Bind(name, None) => { binds.push((name.clone(), s, sk)); }
                    Pattern::Bind(_, Some(_)) => return None,
                    Pattern::Num(n) => {
                        let ok = sk == LfKind::Int && n.is_finite() && n.fract() == 0.0 && n.abs() <= 9007199254740992.0;
                        if ok {
                            ops.push(LOp::Scr(s as u8));
                            ops.push(LOp::Const(*n as i128));
                            ops.push(LOp::Eq);
                        } else {
                            ops.push(LOp::Const(0));
                        }
                        next_jmps.push(ops.len());
                        ops.push(LOp::JmpZ(0));
                    }
                    Pattern::Bool(b) => {
                        if sk == LfKind::Bool {
                            ops.push(LOp::Scr(s as u8));
                            ops.push(LOp::Const(if *b { 1 } else { 0 }));
                            ops.push(LOp::Eq);
                        } else {
                            ops.push(LOp::Const(0));
                        }
                        next_jmps.push(ops.len());
                        ops.push(LOp::JmpZ(0));
                    }
                    Pattern::Nil | Pattern::Str(_) => {
                        ops.push(LOp::Const(0));
                        next_jmps.push(ops.len());
                        ops.push(LOp::JmpZ(0));
                    }
                    Pattern::List(_) | Pattern::Map(_) => return None,
                }
                if let Some(g) = &arm.guard {
                    lf_compile(c, g, ops, binds, Some(LfKind::Bool))?;
                    next_jmps.push(ops.len());
                    ops.push(LOp::JmpZ(0));
                }
                let bk = lf_compile(c, &arm.body, ops, binds, want)?;
                arm_kind = match arm_kind { None => Some(bk), Some(k) if k == bk => Some(k), _ => return None };
                end_jmps.push(ops.len());
                ops.push(LOp::Jmp(0));
                let next_ip = ops.len() as u32;
                for j in next_jmps {
                    match &mut ops[j] { LOp::JmpZ(t) => *t = next_ip, _ => return None }
                }
                binds.truncate(bind_len);
            }
            ops.push(LOp::Fail);
            let end_ip = ops.len() as u32;
            for j in end_jmps {
                match &mut ops[j] { LOp::Jmp(t) => *t = end_ip, _ => return None }
            }
            arm_kind
        }
        _ => None,
    }
}

// ---- side-effect fast path: one hot builtin call (`vec_push`, `dict_set`, ...) in the loop body ----

enum LfStrPiece {
    Lit(String),
    /// `<int|bool expr>` rendered with `str()` semantics (Int -> decimal, Bool -> "true"/"false")
    Num(Vec<LOp>, LfKind),
}

enum LfArg {
    Lit(Value),
    Dyn(Vec<LOp>, LfKind),
    Str(Vec<LfStrPiece>),
}

fn lf_str_pieces(c: &mut LfComp, e: &Expr, binds: &mut Vec<(String, u32, LfKind)>) -> Option<Vec<LfStrPiece>> {
    match e {
        Expr::Str(s) => Some(vec![LfStrPiece::Lit(s.clone())]),
        Expr::Call(callee, args) if args.len() == 1 => {
            if let Expr::Ident(n) = &**callee {
                let shadowed = binds.iter().any(|(nm, _, _)| nm == n) || n == c.param;
                if n == "str" && !shadowed {
                    let mut ops = Vec::new();
                    let k = lf_compile(c, &args[0], &mut ops, binds, None)?;
                    return Some(vec![LfStrPiece::Num(ops, k)]);
                }
            }
            None
        }
        Expr::Binary(op, a, b) if op == "+" => {
            let mut v = lf_str_pieces(c, a, binds)?;
            v.extend(lf_str_pieces(c, b, binds)?);
            Some(v)
        }
        _ => None,
    }
}

enum LfBodyItem {
    Pure(Vec<LOp>),
    Call { name: String, args: Vec<LfArg>, tail: Vec<LOp> },
}

fn lf_side_builtin(name: &str) -> bool {
    matches!(name, "vec_push" | "vec_set" | "dict_set" | "buf_push" | "vec_clear" | "dict_clear")
}

fn lf_call_arg(c: &mut LfComp, e: &Expr, binds: &mut Vec<(String, u32, LfKind)>) -> Option<LfArg> {
    match e {
        Expr::Int(i) => Some(LfArg::Lit(Value::Int(*i))),
        Expr::Bool(b) => Some(LfArg::Lit(Value::Bool(*b))),
        Expr::Str(s) => Some(LfArg::Lit(Value::str(s.clone()))),
        Expr::Ident(n) => {
            if binds.iter().any(|(nm, _, _)| nm == n) || n == c.param {
                let mut ops = Vec::new();
                let k = lf_compile(c, e, &mut ops, binds, None)?;
                Some(LfArg::Dyn(ops, k))
            } else if is_builtin(n) {
                None
            } else {
                // outer value (vec/dict handle, string, list, ...) is immutable: clone once
                let v = lookup(n, &c.lam.globals, &c.frame)?.clone();
                Some(LfArg::Lit(v))
            }
        }
        _ => {
            if let Some(pieces) = lf_str_pieces(c, e, binds) {
                // only reached for str(...) / concat / binary + where both sides are strings
                if pieces.iter().any(|p| matches!(p, LfStrPiece::Num(..))) || matches!(e, Expr::Binary(..)) {
                    return Some(LfArg::Str(pieces));
                }
            }
            let mut ops = Vec::new();
            let k = lf_compile(c, e, &mut ops, binds, None)?;
            if k != LfKind::Int { return None; }
            Some(LfArg::Dyn(ops, k))
        }
    }
}

fn lf_body_item(c: &mut LfComp, e: &Expr, binds: &mut Vec<(String, u32, LfKind)>, want: Option<LfKind>) -> Option<LfBodyItem> {
    if let Expr::When { subject, arms } = e {
        if arms.len() == 1 && matches!(arms[0].pattern, Pattern::Wild) && arms[0].guard.is_none() {
            if let Expr::Call(callee, args) = &**subject {
                if let Expr::Ident(fname) = &**callee {
                    let shadowed = binds.iter().any(|(nm, _, _)| nm == fname) || *fname == c.param;
                    if !shadowed && is_builtin(fname) && lf_side_builtin(fname) {
                        let want_arity = match fname.as_str() { "vec_set" | "dict_set" => 3, "vec_push" | "buf_push" => 2, _ => 1 };
                        if args.len() == want_arity {
                            let mut av = Vec::new();
                            for a in args { av.push(lf_call_arg(c, a, binds)?); }
                            let mut tail: Vec<LOp> = Vec::new();
                            lf_compile(c, &arms[0].body, &mut tail, binds, want)?;
                            return Some(LfBodyItem::Call { name: fname.clone(), args: av, tail });
                        }
                    }
                }
            }
        }
    }
    let mut ops: Vec<LOp> = Vec::new();
    lf_compile(c, e, &mut ops, binds, want)?;
    Some(LfBodyItem::Pure(ops))
}

fn lf_invoke_call(name: &str, args: &[LfArg], vals: &[i128]) -> Option<()> {
    let mut av: Vec<Value> = Vec::with_capacity(args.len());
    let mut out = [0i128; 8];
    for a in args {
        match a {
            LfArg::Lit(v) => av.push(v.clone()),
            LfArg::Dyn(ops, k) => {
                let sp = lexec(ops, vals, &mut out)?;
                if sp != 1 { return None; }
                av.push(if *k == LfKind::Bool { Value::Bool(out[0] != 0) } else { Value::Int(out[0] as i64) });
            }
            LfArg::Str(pieces) => {
                let mut s = String::new();
                for p in pieces {
                    match p {
                        LfStrPiece::Lit(t) => s.push_str(t),
                        LfStrPiece::Num(ops, k) => {
                            let sp = lexec(ops, vals, &mut out)?;
                            if sp != 1 { return None; }
                            if *k == LfKind::Bool { s.push_str(if out[0] != 0 { "true" } else { "false" }); }
                            else { s.push_str(&out[0].to_string()); }
                        }
                    }
                }
                av.push(Value::str(s));
            }
        }
    }
    let holes = HashMap::new();
    call_builtin(name, av, "", &holes).ok()?;
    Some(())
}

#[inline]
fn lexec(ops: &[LOp], vals: &[i128], out: &mut [i128; 8]) -> Option<usize> {
    // Hot path: the operand stack / scratch slots are only read after being written, so avoid
    // zeroing 32 + 16 i128 slots on every condition/body evaluation (two lexec calls/iteration).
    let mut st_mem = std::mem::MaybeUninit::<[i128; 32]>::uninit();
    let st = st_mem.as_mut_ptr() as *mut i128;
    let mut scr_mem = std::mem::MaybeUninit::<[i128; 16]>::uninit();
    let scr = scr_mem.as_mut_ptr() as *mut i128;
    let mut sp: usize = 0;
    let mut ip: usize = 0;
    while ip < ops.len() {
        match ops[ip] {
            LOp::Const(x) => { if sp >= 32 { return None; } unsafe { *st.add(sp) = x; } sp += 1; }
            LOp::Val(i) => { if sp >= 32 { return None; } unsafe { *st.add(sp) = *vals.get(i as usize)?; } sp += 1; }
            LOp::Scr(i) => { if sp >= 32 { return None; } let si = i as usize; if si >= 16 { return None; } unsafe { *st.add(sp) = *scr.add(si); } sp += 1; }
            LOp::PutScr(i) => { if sp == 0 { return None; } sp -= 1; let si = i as usize; if si >= 16 { return None; } unsafe { *scr.add(si) = *st.add(sp); } }
            LOp::Neg => {
                if sp == 0 { return None; }
                let v = unsafe { (*st.add(sp - 1)).checked_neg()? };
                if v < i64::MIN as i128 || v > i64::MAX as i128 { return None; }
                unsafe { *st.add(sp - 1) = v; }
            }
            LOp::Not => { if sp == 0 { return None; } unsafe { let p = st.add(sp - 1); *p = if *p == 0 { 1 } else { 0 }; } }
            LOp::Add | LOp::Sub | LOp::Mul | LOp::Rem => {
                if sp < 2 { return None; }
                let b = unsafe { *st.add(sp - 1) };
                let a = unsafe { *st.add(sp - 2) };
                sp -= 1;
                let r = match ops[ip] {
                    LOp::Add => a.checked_add(b),
                    LOp::Sub => a.checked_sub(b),
                    LOp::Mul => a.checked_mul(b),
                    LOp::Rem => if b == 0 { None } else { a.checked_rem(b) },
                    _ => unreachable!(),
                }?;
                if r < i64::MIN as i128 || r > i64::MAX as i128 { return None; }
                unsafe { *st.add(sp - 1) = r; }
            }
            LOp::Eq | LOp::Ne | LOp::Lt | LOp::Le | LOp::Gt | LOp::Ge => {
                if sp < 2 { return None; }
                let b = unsafe { *st.add(sp - 1) };
                let a = unsafe { *st.add(sp - 2) };
                sp -= 1;
                let r = match ops[ip] {
                    LOp::Eq => a == b, LOp::Ne => a != b,
                    LOp::Lt => a < b, LOp::Le => a <= b,
                    LOp::Gt => a > b, LOp::Ge => a >= b,
                    _ => unreachable!(),
                };
                unsafe { *st.add(sp - 1) = if r { 1 } else { 0 }; }
            }
            LOp::And | LOp::Or => {
                if sp < 2 { return None; }
                let b = unsafe { *st.add(sp - 1) };
                let a = unsafe { *st.add(sp - 2) };
                sp -= 1;
                let r = if matches!(ops[ip], LOp::And) { a != 0 && b != 0 } else { a != 0 || b != 0 };
                unsafe { *st.add(sp - 1) = if r { 1 } else { 0 }; }
            }
            LOp::JmpZ(t) => { if sp == 0 { return None; } sp -= 1; if unsafe { *st.add(sp) } == 0 { ip = t as usize; continue; } }
            LOp::Jmp(t) => { ip = t as usize; continue; }
            LOp::Fail => return None,
        }
        ip += 1;
    }
    if sp > out.len() { return None; }
    for i in 0..sp { out[i] = unsafe { *st.add(i) }; }
    Some(sp)
}

fn loop_while_finish(mut state: Value, cond: &Value, body: &Value, node: &str, holes: &HashMap<String, Value>) -> Result<Value, AilError> {
    loop {
        crate::stdlib::check_cancel(node)?;
        let c = call_value(cond, &[state.clone()], node, holes)?;
        if !c.truthy() { break; }
        let next = call_value(body, &[state.clone()], node, holes)?;
        if let Some(m) = next.as_map_ref() {
            if m.len() == 1 && m.contains_key("__ail_stop__") { return Ok(m["__ail_stop__"].clone()); }
            if m.len() == 1 && m.contains_key("__ail_continue__") { state = m["__ail_continue__"].clone(); continue; }
        }
        if next.is_nil() { break; }
        state = next;
    }
    Ok(state)
}

enum LwOutcome {
    Done(Value),
    /// The fast path already executed side effects; continue generically from this state.
    Continue(Value),
}

fn try_loop_while_fast(args: &[Value], node: &str, holes: &HashMap<String, Value>) -> Result<Option<Value>, AilError> {
    match try_lw_fast_inner(args) {
        None => Ok(None),
        Some(LwOutcome::Done(v)) => Ok(Some(v)),
        Some(LwOutcome::Continue(st)) => Ok(Some(loop_while_finish(st, &args[1], &args[2], node, holes)?)),
    }
}


fn lf_str_pieces_outer(c: &mut LfComp, e: &Expr, pieces: &mut Vec<LfStrPiece>, binds: &mut Vec<(String, u32, LfKind)>) -> Option<()> {
    match e {
        Expr::Str(t) => { pieces.push(LfStrPiece::Lit(t.clone())); Some(()) }
        Expr::Ident(n) => {
            if is_builtin(n) || n == c.param { return None; }
            let v = lookup(n, &c.lam.globals, &c.frame)?;
            if let Some(t) = v.as_str_ref() { pieces.push(LfStrPiece::Lit(t.to_string())); return Some(()); }
            None
        }
        Expr::Binary(op, a, b) if op == "+" => {
            lf_str_pieces_outer(c, a, pieces, binds)?;
            lf_str_pieces_outer(c, b, pieces, binds)
        }
        Expr::Call(callee, cargs) if cargs.len() == 1 => {
            if let Expr::Ident(n) = &**callee {
                if n == "str" && n != c.param {
                    let mut ops = Vec::new();
                    let k = lf_compile(c, &cargs[0], &mut ops, binds, None)?;
                    pieces.push(LfStrPiece::Num(ops, k));
                    return Some(());
                }
            }
            None
        }
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum NKind { Int, Float, Bool }

#[derive(Clone, Copy)]
enum NVal { I(i128), F(f64), B(bool) }

#[derive(Clone, Copy)]
enum NOp {
    ConstI(i128),
    ConstF(f64),
    ConstB(bool),
    Val(u8),
    ToF,
    /// AIL truthiness in value position: numbers are always truthy (only false/nil are falsy).
    Truthy,
    Neg,
    Not,
    AddI, SubI, MulI, RemI,
    AddF, SubF, MulF, DivF, RemF,
    EqI, NeI,
    EqF, NeF,
    /// 0 lt, 1 le, 2 gt, 3 ge on f64 operands
    CmpF(u8),
    EqB, NeB,
    And, Or,
}

#[inline]
fn nv_range_ok(v: i128) -> bool { v >= i64::MIN as i128 && v <= i64::MAX as i128 }

/// Register-stack evaluator for typed numeric/bool state loops (int, float and bool slots).
/// Any overflow / division by zero / unsupported op returns None so the generic loop replays the
/// iteration (expressions are pure, so replay is always safe) and raises the real error.
fn neval(ops: &[NOp], vals: &[NVal], out: &mut [NVal; 12]) -> Option<usize> {
    let mut st = [NVal::I(0); 32];
    let mut sp: usize = 0;
    macro_rules! push { ($v:expr) => {{ if sp >= 32 { return None; } st[sp] = $v; sp += 1; }}; }
    for op in ops {
        match *op {
            NOp::ConstI(i) => push!(NVal::I(i)),
            NOp::ConstF(f) => push!(NVal::F(f)),
            NOp::ConstB(b) => push!(NVal::B(b)),
            NOp::Val(k) => { let v = *vals.get(k as usize)?; push!(v); }
            NOp::ToF => {
                if sp == 0 { return None; }
                st[sp - 1] = match st[sp - 1] {
                    NVal::I(i) => NVal::F(i as f64),
                    NVal::F(f) => NVal::F(f),
                    NVal::B(_) => return None,
                };
            }
            NOp::Truthy => {
                if sp == 0 { return None; }
                st[sp - 1] = match st[sp - 1] { NVal::B(b) => NVal::B(b), _ => NVal::B(true) };
            }
            NOp::Neg => {
                if sp == 0 { return None; }
                st[sp - 1] = match st[sp - 1] {
                    NVal::I(i) => { if i == i64::MIN as i128 { return None; } NVal::I(-i) }
                    NVal::F(f) => NVal::F(-f),
                    NVal::B(_) => return None,
                };
            }
            NOp::Not => {
                if sp == 0 { return None; }
                st[sp - 1] = match st[sp - 1] { NVal::B(b) => NVal::B(!b), _ => return None };
            }
            NOp::AddI | NOp::SubI | NOp::MulI | NOp::RemI => {
                if sp < 2 { return None; }
                let (a, b) = match (st[sp - 2], st[sp - 1]) { (NVal::I(a), NVal::I(b)) => (a, b), _ => return None };
                sp -= 1;
                let r = match *op {
                    NOp::AddI => a.checked_add(b)?,
                    NOp::SubI => a.checked_sub(b)?,
                    NOp::MulI => a.checked_mul(b)?,
                    _ => { if b == 0 { return None; } a.checked_rem(b)? }
                };
                if !nv_range_ok(r) { return None; }
                st[sp - 1] = NVal::I(r);
            }
            NOp::AddF | NOp::SubF | NOp::MulF | NOp::DivF | NOp::RemF => {
                if sp < 2 { return None; }
                let (a, b) = match (st[sp - 2], st[sp - 1]) { (NVal::F(a), NVal::F(b)) => (a, b), _ => return None };
                sp -= 1;
                st[sp - 1] = NVal::F(match *op {
                    NOp::AddF => a + b,
                    NOp::SubF => a - b,
                    NOp::MulF => a * b,
                    NOp::DivF => { if b == 0.0 { return None; } a / b }
                    _ => { if b == 0.0 { return None; } a % b }
                });
            }
            NOp::EqI | NOp::NeI => {
                if sp < 2 { return None; }
                let (a, b) = match (st[sp - 2], st[sp - 1]) { (NVal::I(a), NVal::I(b)) => (a, b), _ => return None };
                sp -= 1;
                st[sp - 1] = NVal::B(if matches!(*op, NOp::EqI) { a == b } else { a != b });
            }
            NOp::EqF | NOp::NeF => {
                if sp < 2 { return None; }
                let (a, b) = match (st[sp - 2], st[sp - 1]) { (NVal::F(a), NVal::F(b)) => (a, b), _ => return None };
                sp -= 1;
                st[sp - 1] = NVal::B(if matches!(*op, NOp::EqF) { a == b } else { a != b });
            }
            NOp::CmpF(code) => {
                if sp < 2 { return None; }
                let (a, b) = match (st[sp - 2], st[sp - 1]) { (NVal::F(a), NVal::F(b)) => (a, b), _ => return None };
                sp -= 1;
                let r = match code { 0 => a < b, 1 => a <= b, 2 => a > b, _ => a >= b };
                st[sp - 1] = NVal::B(r);
            }
            NOp::EqB | NOp::NeB => {
                if sp < 2 { return None; }
                let (a, b) = match (st[sp - 2], st[sp - 1]) { (NVal::B(a), NVal::B(b)) => (a, b), _ => return None };
                sp -= 1;
                st[sp - 1] = NVal::B(if matches!(*op, NOp::EqB) { a == b } else { a != b });
            }
            NOp::And | NOp::Or => {
                if sp < 2 { return None; }
                let (a, b) = match (st[sp - 2], st[sp - 1]) { (NVal::B(a), NVal::B(b)) => (a, b), _ => return None };
                sp -= 1;
                st[sp - 1] = NVal::B(if matches!(*op, NOp::And) { a && b } else { a || b });
            }
        }
    }
    if sp > out.len() { return None; }
    out[..sp].copy_from_slice(&st[..sp]);
    Some(sp)
}

struct FfComp<'a> {
    param: &'a str,
    scalar: bool,
    nested: Option<(usize, usize)>,
    slot_kinds: Vec<NKind>,
    state_n: usize,
    base: usize,
    lam: &'a crate::value::Lambda,
    frame: Vec<(&'a str, Value)>,
    outer: Vec<(String, NVal, NKind)>,
}

/// Compile a pure expression over typed state slots (int / float / bool) into register ops.
/// Mirrors `eval_binary` / `unary_value` semantics: mixed int/float arithmetic converts ints to
/// f64, int/int equality is exact, relational comparisons convert to f64, and anything that would
/// change a slot's kind (int/int `/`, overflow) returns None to let the generic loop handle it.
fn nk_compile(c: &mut FfComp, e: &Expr, ops: &mut Vec<NOp>) -> Option<NKind> {
    match e {
        Expr::Int(i) => { ops.push(NOp::ConstI(*i as i128)); Some(NKind::Int) }
        Expr::Num(n) => { ops.push(NOp::ConstF(*n)); Some(NKind::Float) }
        Expr::Bool(b) => { ops.push(NOp::ConstB(*b)); Some(NKind::Bool) }
        Expr::Ident(n) => {
            if n == c.param {
                if c.scalar { ops.push(NOp::Val(0)); return Some(c.slot_kinds[0]); }
                return None;
            }
            if is_builtin(n) { return None; }
            if let Some(pos) = c.outer.iter().position(|(nm, _, _)| nm == n) {
                ops.push(NOp::Val((c.base + pos) as u8));
                return Some(c.outer[pos].2);
            }
            let v = lookup(n, &c.lam.globals, &c.frame)?;
            let (nv, k) = if let Some(b) = v.as_bool() {
                (NVal::B(b), NKind::Bool)
            } else if let Some(i) = v.as_int() {
                (NVal::I(i as i128), NKind::Int)
            } else if let Some(f) = v.as_num() {
                (NVal::F(f), NKind::Float)
            } else { return None };
            let idx = c.outer.len();
            c.outer.push((n.clone(), nv, k));
            ops.push(NOp::Val((c.base + idx) as u8));
            Some(k)
        }
        Expr::Index(base, idx) => {
            if let Some((rows, cols)) = c.nested {
                if let Expr::Index(inner, cidx) = &**base {
                    if let (Expr::Ident(n), Expr::Int(r), Expr::Int(cc)) = (&**inner, &**cidx, &**idx) {
                        if n == c.param && *r >= 0 && *cc >= 0 && (*r as usize) < rows && (*cc as usize) < cols {
                            let kk = (*r as usize) * cols + (*cc as usize);
                            ops.push(NOp::Val(kk as u8));
                            return Some(c.slot_kinds[kk]);
                        }
                    }
                }
            }
            if let (Expr::Ident(n), Expr::Int(k)) = (&**base, &**idx) {
                if n == c.param && !c.scalar && *k >= 0 && (*k as usize) < c.state_n {
                    ops.push(NOp::Val(*k as u8));
                    return Some(c.slot_kinds[*k as usize]);
                }
            }
            None
        }
        Expr::Unary(op, a) if op == "-" => {
            let k = nk_compile(c, a, ops)?;
            if k == NKind::Bool { return None; }
            ops.push(NOp::Neg);
            Some(k)
        }
        Expr::Unary(op, a) if op == "!" => {
            let k = nk_compile(c, a, ops)?;
            if k != NKind::Bool { ops.push(NOp::Truthy); }
            ops.push(NOp::Not);
            Some(NKind::Bool)
        }
        Expr::Binary(op, a, b) => {
            let mut oa: Vec<NOp> = Vec::new();
            let mut ob: Vec<NOp> = Vec::new();
            let ka = nk_compile(c, a, &mut oa)?;
            let kb = nk_compile(c, b, &mut ob)?;
            // Convert an int operand to float right after its own ops so the stack order stays [a, b].
            let emit_num = |ops: &mut Vec<NOp>, ka: NKind, kb: NKind| {
                ops.extend_from_slice(&oa);
                if ka == NKind::Int { ops.push(NOp::ToF); }
                ops.extend_from_slice(&ob);
                if kb == NKind::Int { ops.push(NOp::ToF); }
            };
            match op.as_str() {
                "+" | "-" | "*" | "%" | "/" => {
                    if ka == NKind::Bool || kb == NKind::Bool { return None; }
                    if ka == NKind::Int && kb == NKind::Int {
                        let inst = match op.as_str() {
                            "+" => NOp::AddI, "-" => NOp::SubI, "*" => NOp::MulI, "%" => NOp::RemI,
                            // int/int `/` may yield int or float dynamically: let the generic loop do it
                            _ => return None,
                        };
                        ops.extend_from_slice(&oa);
                        ops.extend_from_slice(&ob);
                        ops.push(inst);
                        return Some(NKind::Int);
                    }
                    emit_num(ops, ka, kb);
                    ops.push(match op.as_str() {
                        "+" => NOp::AddF, "-" => NOp::SubF, "*" => NOp::MulF, "/" => NOp::DivF, _ => NOp::RemF,
                    });
                    Some(NKind::Float)
                }
                "==" | "!=" => {
                    match (ka, kb) {
                        (NKind::Bool, NKind::Bool) => {
                            ops.extend_from_slice(&oa);
                            ops.extend_from_slice(&ob);
                            ops.push(if op == "==" { NOp::EqB } else { NOp::NeB });
                            Some(NKind::Bool)
                        }
                        (NKind::Int, NKind::Int) => {
                            ops.extend_from_slice(&oa);
                            ops.extend_from_slice(&ob);
                            ops.push(if op == "==" { NOp::EqI } else { NOp::NeI });
                            Some(NKind::Bool)
                        }
                        (NKind::Bool, _) | (_, NKind::Bool) => None,
                        _ => {
                            emit_num(ops, ka, kb);
                            ops.push(if op == "==" { NOp::EqF } else { NOp::NeF });
                            Some(NKind::Bool)
                        }
                    }
                }
                "<" | "<=" | ">" | ">=" => {
                    if ka == NKind::Bool || kb == NKind::Bool { return None; }
                    emit_num(ops, ka, kb);
                    ops.push(NOp::CmpF(match op.as_str() { "<" => 0, "<=" => 1, ">" => 2, _ => 3 }));
                    Some(NKind::Bool)
                }
                "&&" | "||" => {
                    if ka == NKind::Bool { ops.extend_from_slice(&oa); } else { ops.extend_from_slice(&oa); ops.push(NOp::Truthy); }
                    if kb == NKind::Bool { ops.extend_from_slice(&ob); } else { ops.extend_from_slice(&ob); ops.push(NOp::Truthy); }
                    ops.push(if op == "&&" { NOp::And } else { NOp::Or });
                    Some(NKind::Bool)
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Typed loop fast path: scalar float state or a fixed 1..=8 slot list whose slots are numbers
/// (int or float) or bools, held in registers (i128 / f64 / bool) instead of allocating a Value
/// list per iteration. Triggers only when the state contains at least one float (pure int/bool
/// loops use the dedicated int path). Any mismatch (unsupported expression, overflow, division by
/// zero, cancellation) returns None to the generic loop — identical results and errors.
fn try_lw_fast_float(args: &[Value]) -> Option<LwOutcome> {
    let cl = args[1].as_lambda()?;
    let bl = args[2].as_lambda()?;
    if cl.params.len() != 1 || bl.params.len() != 1 { return None; }
    let init = &args[0];
    let (mut vals, slot_kinds, state_n, scalar, nested): (Vec<NVal>, Vec<NKind>, usize, bool, Option<(usize, usize)>);
    if let Some(f) = init.as_num() {
        vals = vec![NVal::F(f)]; slot_kinds = vec![NKind::Float]; state_n = 1; scalar = true; nested = None;
    } else if let Some(xs) = init.as_floats_ref() {
        let n = xs.len();
        if n == 0 || n > 8 { return None; }
        vals = xs.iter().map(|f| NVal::F(*f)).collect();
        slot_kinds = vec![NKind::Float; n]; state_n = n; scalar = false; nested = None;
    } else if init.as_ints_ref().is_some() {
        return None; // all-int lists use the dedicated int fast path
    } else if let Some(xs) = init.as_list_ref() {
        // Try a flat scalar list first.
        let n = xs.len();
        if n > 0 && n <= 8 {
            let mut v = Vec::with_capacity(n);
            let mut ks = Vec::with_capacity(n);
            let mut any_float = false;
            let mut flat = true;
            for x in xs.iter() {
                if let Some(b) = x.as_bool() { v.push(NVal::B(b)); ks.push(NKind::Bool); }
                else if let Some(i) = x.as_int() { v.push(NVal::I(i as i128)); ks.push(NKind::Int); }
                else if let Some(f) = x.as_num() { v.push(NVal::F(f)); ks.push(NKind::Float); any_float = true; }
                else { flat = false; break; }
            }
            if flat {
                if !any_float { return None; }
                vals = v; slot_kinds = ks; state_n = n; scalar = false; nested = None;
            } else {
                // Fixed-shape nested scalar rows: [[int|float|bool, ...], ...]
                let rows = xs.len();
                if rows == 0 || rows > 4 { return None; }
                let mut v: Vec<NVal> = Vec::new();
                let mut ks: Vec<NKind> = Vec::new();
                let mut cols: Option<usize> = None;
                for row in xs.iter() {
                    let mut rv: Vec<NVal> = Vec::new();
                    let mut rk: Vec<NKind> = Vec::new();
                    if let Some(fs) = row.as_floats_ref() {
                        for f in fs { rv.push(NVal::F(*f)); rk.push(NKind::Float); }
                    } else if let Some(is) = row.as_ints_ref() {
                        for i in is { rv.push(NVal::I(*i as i128)); rk.push(NKind::Int); }
                    } else if let Some(rlist) = row.as_list_ref() {
                        for x in rlist.iter() {
                            if let Some(b) = x.as_bool() { rv.push(NVal::B(b)); rk.push(NKind::Bool); }
                            else if let Some(i) = x.as_int() { rv.push(NVal::I(i as i128)); rk.push(NKind::Int); }
                            else if let Some(f) = x.as_num() { rv.push(NVal::F(f)); rk.push(NKind::Float); }
                            else { return None; }
                        }
                    } else { return None; }
                    if rv.is_empty() || rv.len() > 4 { return None; }
                    match cols { None => cols = Some(rv.len()), Some(c) if c == rv.len() => {}, _ => return None }
                    v.extend_from_slice(&rv); ks.extend_from_slice(&rk);
                }
                let cols = cols?;
                if rows * cols > 12 { return None; }
                vals = v; slot_kinds = ks; state_n = rows * cols; scalar = false; nested = Some((rows, cols));
            }
        } else { return None; }
    } else {
        return None;
    }
    let mut cops: Vec<NOp> = Vec::new();
    let cond_outer_len;
    {
        let mut cc = FfComp {
            param: cl.params[0].as_str(), scalar, nested, slot_kinds: slot_kinds.clone(), state_n, base: state_n, lam: &cl,
            frame: cl.locals.iter().map(|(k, v)| (k.as_str(), v.clone())).collect(),
            outer: Vec::new(),
        };
        let k = nk_compile(&mut cc, &cl.body, &mut cops)?;
        if k != NKind::Bool { cops.push(NOp::Truthy); }
        for (_, nv, _) in &cc.outer { vals.push(*nv); }
        cond_outer_len = cc.outer.len();
    }
    let mut bops: Vec<NOp> = Vec::new();
    {
        let mut bc = FfComp {
            param: bl.params[0].as_str(), scalar, nested, slot_kinds: slot_kinds.clone(), state_n, base: state_n + cond_outer_len, lam: &bl,
            frame: bl.locals.iter().map(|(k, v)| (k.as_str(), v.clone())).collect(),
            outer: Vec::new(),
        };
        if scalar {
            let k = nk_compile(&mut bc, &bl.body, &mut bops)?;
            if k != slot_kinds[0] { return None; }
        } else if let Some((rows, cols)) = nested {
            let rows_e = match &bl.body { Expr::List(rs) if rs.len() == rows => rs, _ => return None };
            for (ri, r) in rows_e.iter().enumerate() {
                // Row alias: `s[ri]` copies that row's slots unchanged.
                if let Expr::Index(a, b) = r {
                    if matches!(&**a, Expr::Ident(p) if p == bl.params[0].as_str()) {
                        if let Expr::Int(k) = &**b {
                            if *k >= 0 && (*k as usize) < rows {
                                let base = (*k as usize) * cols;
                                for c in 0..cols {
                                    bops.push(NOp::Val((base + c) as u8));
                                    if slot_kinds[base + c] != slot_kinds[ri * cols + c] { return None; }
                                }
                                continue;
                            }
                        }
                    }
                }
                let cols_e = match r { Expr::List(cs) if cs.len() == cols => cs, _ => return None };
                for (c, e) in cols_e.iter().enumerate() {
                    let k = nk_compile(&mut bc, e, &mut bops)?;
                    if k != slot_kinds[ri * cols + c] { return None; }
                }
            }
        } else {
            let items = match &bl.body { Expr::List(items) if items.len() == state_n => items, _ => return None };
            for (i, it) in items.iter().enumerate() {
                let k = nk_compile(&mut bc, it, &mut bops)?;
                if k != slot_kinds[i] { return None; }
            }
        }
        for (_, nv, _) in &bc.outer { vals.push(*nv); }
    }
    let mut res = [NVal::I(0); 12];
    let mut tick: u32 = 0;
    loop {
        tick = tick.wrapping_add(1);
        if (tick & 0xff) == 0 && crate::stdlib::task_cancelled() { return None; }
        let sp = neval(&cops, &vals, &mut res)?;
        if sp != 1 { return None; }
        match res[0] {
            NVal::B(true) => {}
            NVal::B(false) => break,
            _ => return None,
        }
        let sp = neval(&bops, &vals, &mut res)?;
        if sp != state_n { return None; }
        for k in 0..state_n {
            let ok = match (&res[k], &slot_kinds[k]) {
                (NVal::I(v), NKind::Int) => nv_range_ok(*v),
                (NVal::F(_), NKind::Float) | (NVal::B(_), NKind::Bool) => true,
                _ => false,
            };
            if !ok { return None; }
        }
        vals[..state_n].copy_from_slice(&res[..state_n]);
    }
    if scalar {
        match vals[0] { NVal::F(f) => Some(LwOutcome::Done(Value::Num(f))), _ => None }
    } else if let Some((rows, cols)) = nested {
        let mut out_rows = Vec::with_capacity(rows);
        for r in 0..rows {
            let mut row = Vec::with_capacity(cols);
            for c in 0..cols {
                let v = &vals[r * cols + c];
                let val = match (v, &slot_kinds[r * cols + c]) {
                    (NVal::I(x), NKind::Int) => Value::Int(*x as i64),
                    (NVal::F(f), NKind::Float) => Value::Num(*f),
                    (NVal::B(b), NKind::Bool) => Value::Bool(*b),
                    _ => return None,
                };
                row.push(val);
            }
            out_rows.push(Value::list(row));
        }
        Some(LwOutcome::Done(Value::list(out_rows)))
    } else if slot_kinds.iter().all(|k| *k == NKind::Float) {
        Some(LwOutcome::Done(Value::floats(vals[..state_n].iter().map(|v| match v { NVal::F(f) => *f, _ => 0.0 }).collect())))
    } else {
        let mut out = Vec::with_capacity(state_n);
        for (i, v) in vals[..state_n].iter().enumerate() {
            match (v, &slot_kinds[i]) {
                (NVal::I(x), NKind::Int) => out.push(Value::Int(*x as i64)),
                (NVal::F(f), NKind::Float) => out.push(Value::Num(*f)),
                (NVal::B(b), NKind::Bool) => out.push(Value::Bool(*b)),
                _ => return None,
            }
        }
        Some(LwOutcome::Done(Value::list(out)))
    }
}

/// String-accumulator loop fast path: `loop_while(s0, s => len(s) <|<= B, s => s + <outer-only str>)`.
/// The appended chunk depends only on loop-invariant outer values, so the iteration count is
/// computed arithmetically and the result is built in one growing buffer (O(n) instead of the
/// generic O(n^2) copy-per-iteration). Pure: any bailout (non-string init, erroring bound,
/// cancellation, >1 GiB result) returns None and the generic loop handles it.
fn try_lw_fast_string(args: &[Value]) -> Option<LwOutcome> {
    let cl = args[1].as_lambda()?;
    let bl = args[2].as_lambda()?;
    if cl.params.len() != 1 || bl.params.len() != 1 { return None; }
    let init_s = args[0].as_str_ref()?.to_string();
    let (is_lt, bound_expr) = match &cl.body {
        Expr::Binary(op, a, b) if op == "<" || op == "<=" => {
            let ok = matches!(&**a, Expr::Call(callee, cargs)
                if matches!(&**callee, Expr::Ident(n) if n == "len")
                && cargs.len() == 1
                && matches!(&cargs[0], Expr::Ident(p) if *p == cl.params[0]));
            if !ok { return None; }
            (op == "<", &**b)
        }
        _ => return None,
    };
    let mut bvals: Vec<i128> = Vec::new();
    let mut bops: Vec<LOp> = Vec::new();
    {
        let mut bc = LfComp {
            param: "\u{0}", param_kind: LfKind::Int, scalar: true, state_n: 0, base: 0, lam: &cl,
            frame: cl.locals.iter().map(|(k, v)| (k.as_str(), v.clone())).collect(),
            outer: Vec::new(), scratch: 0,
        };
        let mut binds: Vec<(String, u32, LfKind)> = Vec::new();
        lf_compile(&mut bc, bound_expr, &mut bops, &mut binds, Some(LfKind::Int))?;
        if !binds.is_empty() { return None; }
        for (_, raw, _) in &bc.outer { bvals.push(*raw); }
    }
    let mut out = [0i128; 8];
    if lexec(&bops, &bvals, &mut out) != Some(1) { return None; }
    let bound = out[0];
    let bp = bl.params[0].as_str();
    let rhs = match &bl.body {
        Expr::Binary(op, a, b) if op == "+" && matches!(&**a, Expr::Ident(p) if *p == bp) => &**b,
        _ => return None,
    };
    let mut vals: Vec<i128> = Vec::new();
    let mut pieces: Vec<LfStrPiece> = Vec::new();
    {
        let mut bc = LfComp {
            param: "\u{0}", param_kind: LfKind::Int, scalar: true, state_n: 0, base: 0, lam: &bl,
            frame: bl.locals.iter().map(|(k, v)| (k.as_str(), v.clone())).collect(),
            outer: Vec::new(), scratch: 0,
        };
        let mut binds: Vec<(String, u32, LfKind)> = Vec::new();
        lf_str_pieces_outer(&mut bc, rhs, &mut pieces, &mut binds)?;
        if !binds.is_empty() { return None; }
        for (_, raw, _) in &bc.outer { vals.push(*raw); }
    }
    let mut chunk = String::new();
    for p in &pieces {
        match p {
            LfStrPiece::Lit(t) => chunk.push_str(t),
            LfStrPiece::Num(ops, k) => {
                if lexec(ops, &vals, &mut out) != Some(1) { return None; }
                if *k == LfKind::Bool { chunk.push_str(if out[0] != 0 { "true" } else { "false" }); }
                else { chunk.push_str(&out[0].to_string()); }
            }
        }
    }
    let init_len = init_s.len() as i128;
    let clen = chunk.len() as i128;
    let cond = |len: i128| if is_lt { len < bound } else { len <= bound };
    if clen == 0 {
        if !cond(init_len) { return Some(LwOutcome::Done(Value::str(init_s))); }
        return None; // forever-loop: let the generic loop spin and honour cancellation
    }
    let k: i128 = if is_lt {
        if init_len >= bound { 0 } else { (bound - init_len + clen - 1) / clen }
    } else if init_len > bound { 0 } else { (bound - init_len) / clen + 1 };
    let k = k.max(0) as usize;
    let total = (init_s.len() as u128).checked_add((k as u128).checked_mul(clen as u128)?)?;
    if total > (1u128 << 30) { return None; }
    let mut s = String::with_capacity(total as usize);
    s.push_str(&init_s);
    for j in 0..k {
        if j > 0 && (j & 0xff) == 0 && crate::stdlib::task_cancelled() { return None; }
        s.push_str(&chunk);
    }
    Some(LwOutcome::Done(Value::str(s)))
}

#[derive(Clone, Copy)]
enum TightState { Scalar, Flat(usize), Nested { rows: usize, cols: usize } }

fn tight_leaf(e: &Expr, param: &str, shape: TightState) -> Option<FOp> {
    match shape {
        TightState::Scalar => {
            if matches!(e, Expr::Ident(n) if n == param) { Some(FOp::Param(0)) } else { None }
        }
        TightState::Flat(n) => {
            if let Expr::Index(a, b) = e {
                if matches!(&**a, Expr::Ident(p) if p == param) {
                    if let Expr::Int(k) = &**b {
                        if *k >= 0 && (*k as usize) < n { return Some(FOp::Param(*k as u8)); }
                    }
                }
            }
            None
        }
        TightState::Nested { rows, cols } => {
            if let Expr::Index(a, b) = e {
                if let Expr::Index(aa, bb) = &**a {
                    if matches!(&**aa, Expr::Ident(p) if p == param) {
                        if let (Expr::Int(r), Expr::Int(c)) = (&**bb, &**b) {
                            if *r >= 0 && *c >= 0 && (*r as usize) < rows && (*c as usize) < cols {
                                return Some(FOp::Param(((*r as usize) * cols + *c as usize) as u8));
                            }
                        }
                    }
                }
            }
            None
        }
    }
}

fn tight_compile_num(e: &Expr, param: &str, shape: TightState, out: &mut Vec<FOp>) -> Option<()> {
    if let Some(op) = tight_leaf(e, param, shape) { out.push(op); return Some(()); }
    match e {
        Expr::Int(i) => { out.push(FOp::Const(*i as i128)); Some(()) }
        Expr::Unary(op, x) if op == "-" => { tight_compile_num(x, param, shape, out)?; out.push(FOp::Neg); Some(()) }
        Expr::Binary(op, a, b) if matches!(op.as_str(), "+" | "-" | "*" | "%") => {
            let inst = match op.as_str() { "+" => FOp::Add, "-" => FOp::Sub, "*" => FOp::Mul, _ => FOp::Rem };
            tight_compile_num(a, param, shape, out)?;
            tight_compile_num(b, param, shape, out)?;
            out.push(inst);
            Some(())
        }
        _ => None,
    }
}

fn tight_compile_bool(e: &Expr, param: &str, shape: TightState, out: &mut Vec<FOp>) -> Option<()> {
    match e {
        Expr::Bool(b) => { out.push(FOp::Const(if *b { 1 } else { 0 })); Some(()) }
        Expr::Unary(op, x) if op == "!" => { tight_compile_bool(x, param, shape, out)?; out.push(FOp::Not); Some(()) }
        Expr::Binary(op, a, b) if op == "&&" || op == "||" => {
            tight_compile_bool(a, param, shape, out)?;
            tight_compile_bool(b, param, shape, out)?;
            out.push(if op == "&&" { FOp::And } else { FOp::Or });
            Some(())
        }
        Expr::Binary(op, a, b) if matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=") => {
            let inst = match op.as_str() {
                "==" => FOp::Eq, "!=" => FOp::Ne, "<" => FOp::Lt, "<=" => FOp::Le, ">" => FOp::Gt, _ => FOp::Ge,
            };
            tight_compile_num(a, param, shape, out)?;
            tight_compile_num(b, param, shape, out)?;
            out.push(inst);
            Some(())
        }
        // Bare numeric conditions (any number is truthy in AIL, including 0) fall through
        // to the existing NVal/f64 fast paths and the generic loop.
        _ => None,
    }
}

fn map_slot_index(keys: &[String], k: &str) -> Option<u8> {
    keys.iter().position(|x| x == k).map(|i| i as u8)
}

fn map_leaf(e: &Expr, param: &str, keys: &[String], locals: &[String]) -> Option<FOp> {
    if let Expr::Ident(n) = e {
        if let Some(pos) = locals.iter().position(|x| x == n) {
            return Some(FOp::Param((keys.len() + pos) as u8));
        }
        return None;
    }
    if let Expr::Index(a, b) = e {
        if matches!(&**a, Expr::Ident(p) if p == param) {
            if let Expr::Str(k) = &**b {
                if let Some(slot) = map_slot_index(keys, k) { return Some(FOp::Param(slot)); }
            }
        }
    }
    None
}

fn map_compile_num(e: &Expr, param: &str, keys: &[String], locals: &[String], out: &mut Vec<FOp>) -> Option<()> {
    if let Some(op) = map_leaf(e, param, keys, locals) { out.push(op); return Some(()); }
    match e {
        Expr::Int(i) => { out.push(FOp::Const(*i as i128)); Some(()) }
        Expr::Unary(op, x) if op == "-" => { map_compile_num(x, param, keys, locals, out)?; out.push(FOp::Neg); Some(()) }
        Expr::Binary(op, a, b) if matches!(op.as_str(), "+" | "-" | "*" | "%") => {
            let inst = match op.as_str() { "+" => FOp::Add, "-" => FOp::Sub, "*" => FOp::Mul, _ => FOp::Rem };
            map_compile_num(a, param, keys, locals, out)?;
            map_compile_num(b, param, keys, locals, out)?;
            out.push(inst);
            Some(())
        }
        _ => None,
    }
}

fn map_compile_bool(e: &Expr, param: &str, keys: &[String], locals: &[String], out: &mut Vec<FOp>) -> Option<()> {
    match e {
        Expr::Bool(b) => { out.push(FOp::Const(if *b { 1 } else { 0 })); Some(()) }
        Expr::Unary(op, x) if op == "!" => { map_compile_bool(x, param, keys, locals, out)?; out.push(FOp::Not); Some(()) }
        Expr::Binary(op, a, b) if op == "&&" || op == "||" => {
            map_compile_bool(a, param, keys, locals, out)?;
            map_compile_bool(b, param, keys, locals, out)?;
            out.push(if op == "&&" { FOp::And } else { FOp::Or });
            Some(())
        }
        Expr::Binary(op, a, b) if matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=") => {
            let inst = match op.as_str() {
                "==" => FOp::Eq, "!=" => FOp::Ne, "<" => FOp::Lt, "<=" => FOp::Le, ">" => FOp::Gt, _ => FOp::Ge,
            };
            map_compile_num(a, param, keys, locals, out)?;
            map_compile_num(b, param, keys, locals, out)?;
            out.push(inst);
            Some(())
        }
        _ => None,
    }
}

/// Register fast path for fixed-shape scalar-int map `loop_while` states, e.g.
/// `loop_while({i: 0, sum: 0}, s => s["i"] < n, s => {i: s["i"] + 1, sum: s["sum"] + s["i"]})`.
/// Top-level `let` chains in the body become extra per-iteration registers. The condition and
/// body fields compile to `FOp` stacks over i128 registers; no map/value allocation per round.
/// Pure, so any mismatch bails to the generic loop.
fn try_lw_fast_map(args: &[Value]) -> Option<Value> {
    let cl = args[1].as_lambda()?;
    let bl = args[2].as_lambda()?;
    if cl.params.len() != 1 || bl.params.len() != 1 { return None; }
    let init_map = args[0].as_map_ref()?;
    let mut let_forms: Vec<(String, &Expr)> = Vec::new();
    let mut cur: &Expr = &bl.body;
    while let Expr::Let(name, val, rest) = cur {
        if let_forms.iter().any(|(x, _)| x == name) { return None; }
        let_forms.push((name.clone(), &**val));
        cur = &**rest;
    }
    let bentries = match cur { Expr::Map(fs) => fs, _ => return None };
    let mut keys: Vec<String> = Vec::new();
    for (k, _) in bentries { keys.push(k.to_string()); }
    keys.sort();
    keys.dedup();
    if keys.len() != bentries.len() || keys.is_empty() || keys.len() > 12 || keys.len() + let_forms.len() > 24 { return None; }
    let mut local_names: Vec<String> = Vec::new();
    let mut local_bops: Vec<Vec<FOp>> = Vec::new();
    for (name, val) in &let_forms {
        let mut ops = Vec::new();
        map_compile_num(val, &bl.params[0], &keys, &local_names, &mut ops)?;
        if !valid_prog(&ops) { return None; }
        local_names.push(name.clone());
        local_bops.push(ops);
    }
    let mut init_vals: Vec<i64> = Vec::with_capacity(keys.len());
    for k in &keys { init_vals.push(init_map.get(k)?.as_int()?); }
    if init_map.len() != keys.len() { return None; }
    let mut cops: Vec<FOp> = Vec::new();
    map_compile_bool(&cl.body, &cl.params[0], &keys, &[], &mut cops)?;
    if !valid_prog(&cops) { return None; }
    let mut bexprs: Vec<Option<&Expr>> = vec![None; keys.len()];
    for (k, v) in bentries {
        let pos = keys.iter().position(|x| x == k.as_str())?;
        if bexprs[pos].is_some() { return None; }
        bexprs[pos] = Some(v);
    }
    let mut bops: Vec<Vec<FOp>> = Vec::with_capacity(keys.len());
    for v in bexprs {
        let e = v?;
        let mut ops = Vec::new();
        map_compile_num(e, &bl.params[0], &keys, &local_names, &mut ops)?;
        if !valid_prog(&ops) { return None; }
        bops.push(ops);
    }
    let nslots = keys.len();
    let total = nslots + local_names.len();
    let mut vals: Vec<i128> = init_vals.iter().map(|v| *v as i128).collect();
    let mut work: Vec<i128> = Vec::with_capacity(total);
    let mut next_state: Vec<i128> = vec![0; nslots];
    let mut tick: u32 = 0;
    loop {
        tick = tick.wrapping_add(1);
        if (tick & 0xff) == 0 && crate::stdlib::task_cancelled() { return None; }
        let c = eval_num_expr(&cops, &vals)?;
        if c == 0 { break; }
        work.clear();
        work.extend_from_slice(&vals);
        for ops in &local_bops {
            let v = eval_num_expr(ops, &work)?;
            if v < i64::MIN as i128 || v > i64::MAX as i128 { return None; }
            work.push(v);
        }
        for k in 0..nslots {
            let v = eval_num_expr(&bops[k], &work)?;
            if v < i64::MIN as i128 || v > i64::MAX as i128 { return None; }
            next_state[k] = v;
        }
        std::mem::swap(&mut vals, &mut next_state);
    }
    let mut out = std::collections::BTreeMap::new();
    for (k, v) in keys.iter().zip(vals.iter()) {
        out.insert(k.clone(), Value::Int(*v as i64));
    }
    Some(Value::map(out))
}

/// Tight register loop for pure-int scalar, flat-int-list and fixed-shape nested-int-list
/// `loop_while` states: expressions compile once to `FOp` stacks over i128 registers and the
/// loop runs without per-iteration list/value allocations. Pure, so any bailout (overflow,
/// `% 0`, cancellation, unsupported shape) returns None and the generic path replays from the
/// initial state with identical semantics/errors.
fn try_lw_fast_tight(args: &[Value]) -> Option<Value> {
    let cl = args[1].as_lambda()?;
    let bl = args[2].as_lambda()?;
    if cl.params.len() != 1 || bl.params.len() != 1 { return None; }
    let init = &args[0];
    let (vals, shape): (Vec<i64>, TightState) = if let Some(i) = init.as_int() {
        (vec![i], TightState::Scalar)
    } else if let Some(xs) = init.as_ints_ref() {
        let n = xs.len();
        if n == 0 || n > 8 { return None; }
        (xs.to_vec(), TightState::Flat(n))
    } else if let Some(xs) = init.as_list_ref() {
        let n = xs.len();
        if n == 0 || n > 8 { return None; }
        let mut v = Vec::with_capacity(n);
        let mut flat = true;
        for x in xs.iter() {
            if let Some(i) = x.as_int() { v.push(i); } else { flat = false; break; }
        }
        if flat {
            (v, TightState::Flat(n))
        } else {
            // Nested fixed-shape list of ints: [[a,b],[c,d],...]
            let mut rows_v: Vec<Vec<i64>> = Vec::new();
            let mut cols: Option<usize> = None;
            for row in xs.iter() {
                let row_i: Vec<i64> = if let Some(r) = row.as_ints_ref() { r.to_vec() }
                    else if let Some(r) = row.as_list_ref() {
                        let mut rv = Vec::with_capacity(r.len());
                        for x in r.iter() { rv.push(x.as_int()?); }
                        rv
                    } else { return None; };
                if row_i.is_empty() || row_i.len() > 4 { return None; }
                match cols { None => cols = Some(row_i.len()), Some(c) if c == row_i.len() => {}, _ => return None }
                rows_v.push(row_i);
                if rows_v.len() > 4 { return None; }
            }
            let cols = cols?;
            if rows_v.len() * cols > 12 { return None; }
            let mut v = Vec::with_capacity(rows_v.len() * cols);
            for r in &rows_v { v.extend_from_slice(r); }
            (v, TightState::Nested { rows: rows_v.len(), cols })
        }
    } else { return None; };
    let p = &cl.params[0];
    let mut cops: Vec<FOp> = Vec::new();
    tight_compile_bool(&cl.body, p, shape, &mut cops)?;
    if !valid_prog(&cops) { return None; }
    let mut bops: Vec<Vec<FOp>> = Vec::new();
    {
        let bp = &bl.params[0];
        match shape {
            TightState::Scalar => {
                let mut ops = Vec::new();
                tight_compile_num(&bl.body, bp, shape, &mut ops)?;
                if !valid_prog(&ops) { return None; }
                bops.push(ops);
            }
            TightState::Flat(n) => {
                let items = match &bl.body { Expr::List(items) if items.len() == n => items, _ => return None };
                for it in items {
                    let mut ops = Vec::new();
                    tight_compile_num(it, bp, shape, &mut ops)?;
                    if !valid_prog(&ops) { return None; }
                    bops.push(ops);
                }
            }
            TightState::Nested { rows, cols } => {
                let rows_e = match &bl.body { Expr::List(rs) if rs.len() == rows => rs, _ => return None };
                for (ri, r) in rows_e.iter().enumerate() {
                    // Row alias: `s[ri]` copies that row's slots unchanged.
                    if let Expr::Index(a, b) = r {
                        if matches!(&**a, Expr::Ident(p) if p == bp) {
                            if let Expr::Int(k) = &**b {
                                if *k >= 0 && (*k as usize) < rows {
                                    let base = (*k as usize) * cols;
                                    for c in 0..cols {
                                        bops.push(vec![FOp::Param((base + c) as u8)]);
                                    }
                                    continue;
                                }
                            }
                        }
                    }
                    let _ = ri;
                    let cols_e = match r { Expr::List(cs) if cs.len() == cols => cs, _ => return None };
                    for c in cols_e {
                        let mut ops = Vec::new();
                        tight_compile_num(c, bp, shape, &mut ops)?;
                        if !valid_prog(&ops) { return None; }
                        bops.push(ops);
                    }
                }
            }
        }
    }
    let mut i128vals: [i128; 12] = [0; 12];
    for (k, v) in vals.iter().enumerate() { i128vals[k] = *v as i128; }
    let nslots = vals.len();
    if let TightState::Scalar = shape {
        if let Some(aff) = affine_from_expr(&bl.body, &bl.params[0]) {
            if let Some(pred) = pred_from_expr(&cl.body, &cl.params[0]) {
                let mut x = vals[0];
                let mut tick: u32 = 0;
                loop {
                    tick = tick.wrapping_add(1);
                    if (tick & 0xff) == 0 && crate::stdlib::task_cancelled() { return None; }
                    if !pred_eval(&pred, x)? { break; }
                    let nx = aff.0.checked_mul(x)?.checked_add(aff.1)?;
                    x = nx;
                }
                return Some(Value::Int(x));
            }
        }
    }
    let mut tick: u32 = 0;
    let mut next_mem = std::mem::MaybeUninit::<[i128; 12]>::uninit();
    let next = next_mem.as_mut_ptr() as *mut i128;
    loop {
        tick = tick.wrapping_add(1);
        if (tick & 0xff) == 0 && crate::stdlib::task_cancelled() { return None; }
        let c = eval_num_expr(&cops, &i128vals[..nslots])?;
        if c == 0 { break; }
        for k in 0..nslots {
            let v = eval_num_expr(&bops[k], &i128vals[..nslots])?;
            if v < i64::MIN as i128 || v > i64::MAX as i128 { return None; }
            unsafe { *next.add(k) = v; }
        }
        for k in 0..nslots { i128vals[k] = unsafe { *next.add(k) }; }
    }
    Some(match shape {
        TightState::Scalar => Value::Int(i128vals[0] as i64),
        TightState::Flat(_) => Value::ints(i128vals[..nslots].iter().map(|v| *v as i64).collect()),
        TightState::Nested { rows, cols } => {
            let mut out = Vec::with_capacity(rows);
            for r in 0..rows {
                let row: Vec<Value> = (0..cols).map(|c| Value::Int(i128vals[r * cols + c] as i64)).collect();
                out.push(Value::list(row));
            }
            Value::list(out)
        }
    })
}

fn try_lw_fast_inner(args: &[Value]) -> Option<LwOutcome> {
    if let Some(v) = try_lw_fast_map(args) { return Some(LwOutcome::Done(v)); }
    if let Some(v) = try_lw_fast_tight(args) { return Some(LwOutcome::Done(v)); }
    if let Some(r) = try_lw_fast_string(args) { return Some(r); }
    if let Some(r) = try_lw_fast_float(args) { return Some(r); }
    let cl = args[1].as_lambda()?;
    let bl = args[2].as_lambda()?;
    if cl.params.len() != 1 || bl.params.len() != 1 { return None; }
    let init = &args[0];
    let (mut vals, state_n, scalar, param_kind): (Vec<i128>, usize, bool, LfKind);
    if let Some(i) = init.as_int() {
        vals = vec![i as i128]; state_n = 1; scalar = true; param_kind = LfKind::Int;
    } else if let Some(b) = init.as_bool() {
        vals = vec![if b { 1 } else { 0 }]; state_n = 1; scalar = true; param_kind = LfKind::Bool;
    } else if let Some(xs) = init.as_ints_ref() {
        let n = xs.len();
        if n == 0 || n > 8 { return None; }
        vals = xs.iter().map(|x| *x as i128).collect();
        state_n = n; scalar = false; param_kind = LfKind::Int;
    } else if let Some(xs) = init.as_list_ref() {
        let n = xs.len();
        if n == 0 || n > 8 { return None; }
        let mut v = Vec::with_capacity(n);
        for x in xs.iter() { v.push(x.as_int()? as i128); }
        vals = v; state_n = n; scalar = false; param_kind = LfKind::Int;
    } else {
        return None;
    }
    let mut cops: Vec<LOp> = Vec::new();
    let mut cbinds: Vec<(String, u32, LfKind)> = Vec::new();
    let cond_outer_len;
    {
        let mut cc = LfComp {
            param: cl.params[0].as_str(), param_kind, scalar, state_n, base: state_n, lam: &cl,
            frame: cl.locals.iter().map(|(k, v)| (k.as_str(), v.clone())).collect(),
            outer: Vec::new(), scratch: 0,
        };
        lf_compile(&mut cc, &cl.body, &mut cops, &mut cbinds, Some(LfKind::Bool))?;
        for (_, raw, _) in &cc.outer { vals.push(*raw); }
        cond_outer_len = cc.outer.len();
    }
    let mut res = [0i128; 8];
    // Pure body attempt: runs as one stack program with no calls.
    let mut pure_ops: Vec<LOp> = Vec::new();
    let mut pure_ok = false;
    {
        let mut bc = LfComp {
            param: bl.params[0].as_str(), param_kind, scalar, state_n, base: state_n + cond_outer_len, lam: &bl,
            frame: bl.locals.iter().map(|(k, v)| (k.as_str(), v.clone())).collect(),
            outer: Vec::new(), scratch: 0,
        };
        let mut bbinds: Vec<(String, u32, LfKind)> = Vec::new();
        let attempt: Option<()> = (|| {
            if scalar {
                lf_compile(&mut bc, &bl.body, &mut pure_ops, &mut bbinds, Some(param_kind))?;
            } else {
                let items = match &bl.body { Expr::List(items) if items.len() == state_n => items, _ => return None };
                for it in items { lf_compile(&mut bc, it, &mut pure_ops, &mut bbinds, Some(LfKind::Int))?; }
            }
            Some(())
        })();
        if attempt.is_some() {
            for (_, raw, _) in &bc.outer { vals.push(*raw); }
            pure_ok = true;
        }
    }
    if pure_ok {
        let mut tick: u32 = 0;
        loop {
            tick = tick.wrapping_add(1);
            if (tick & 0xff) == 0 && crate::stdlib::task_cancelled() { return None; }
            let sp = lexec(&cops, &vals, &mut res)?;
            if sp != 1 { return None; }
            if res[0] == 0 { break; }
            let sp = lexec(&pure_ops, &vals, &mut res)?;
            if sp != state_n { return None; }
            if !scalar {
                for k in 0..state_n {
                    if res[k] < i64::MIN as i128 || res[k] > i64::MAX as i128 { return None; }
                }
            }
            for k in 0..state_n { vals[k] = res[k]; }
        }
    } else {
        // Side-effect attempt: body items are pure int exprs plus at most one hot builtin call.
        let mut item_ops: Vec<Vec<LOp>> = Vec::new();
        let mut call_name = String::new();
        let mut call_args: Vec<LfArg> = Vec::new();
        let mut have_call = false;
        {
            let mut bc = LfComp {
                param: bl.params[0].as_str(), param_kind, scalar, state_n, base: state_n + cond_outer_len, lam: &bl,
                frame: bl.locals.iter().map(|(k, v)| (k.as_str(), v.clone())).collect(),
                outer: Vec::new(), scratch: 0,
            };
            let mut bbinds: Vec<(String, u32, LfKind)> = Vec::new();
            let src_items: Vec<&Expr> = if scalar {
                vec![&bl.body]
            } else {
                match &bl.body { Expr::List(items) if items.len() == state_n => items.iter().collect(), _ => return None }
            };
            for it in src_items {
                let want = Some(if scalar { param_kind } else { LfKind::Int });
                match lf_body_item(&mut bc, it, &mut bbinds, want)? {
                    LfBodyItem::Pure(ops) => item_ops.push(ops),
                    LfBodyItem::Call { name, args, tail } => {
                        if have_call { return None; }
                        have_call = true;
                        call_name = name;
                        call_args = args;
                        item_ops.push(tail);
                    }
                }
            }
            if !have_call { return None; }
            for (_, raw, _) in &bc.outer { vals.push(*raw); }
        }
        let bail = |vals: &[i128]| -> Option<LwOutcome> {
            let st = if scalar {
                if param_kind == LfKind::Bool { Value::Bool(vals[0] != 0) } else { Value::Int(vals[0] as i64) }
            } else {
                Value::ints(vals[..state_n].iter().map(|v| *v as i64).collect())
            };
            Some(LwOutcome::Continue(st))
        };
        let mut tmp = [0i128; 8];
        let mut pres = [0i128; 8];
        let mut tick: u32 = 0;
        loop {
            tick = tick.wrapping_add(1);
            if (tick & 0xff) == 0 && crate::stdlib::task_cancelled() { return bail(&vals); }
            let sp = match lexec(&cops, &vals, &mut res) { Some(sp) => sp, None => return bail(&vals) };
            if sp != 1 { return bail(&vals); }
            if res[0] == 0 { break; }
            // Pure items (including the when-arm body) are evaluated before the call, so a bailout here
            // never leaves a side effect behind for the generic loop to replay.
            if item_ops.len() != state_n { return bail(&vals); }
            for k in 0..state_n {
                let ok = match lexec(&item_ops[k], &vals, &mut tmp) {
                    Some(1) => tmp[0] >= i64::MIN as i128 && tmp[0] <= i64::MAX as i128,
                    _ => false,
                };
                if !ok { return bail(&vals); }
                pres[k] = tmp[0];
            }
            if lf_invoke_call(&call_name, &call_args, &vals).is_none() { return bail(&vals); }
            for k in 0..state_n { vals[k] = pres[k]; }
        }
    }
    Some(LwOutcome::Done(if scalar {
        if param_kind == LfKind::Bool { Value::Bool(vals[0] != 0) } else { Value::Int(vals[0] as i64) }
    } else {
        Value::ints(vals[..state_n].iter().map(|v| *v as i64).collect())
    }))
}

fn call_builtin(name: &str, mut args: Vec<Value>, node: &str, holes: &HashMap<String, Value>) -> Result<Value, AilError> {
    if args.get(0).map(|v| v.as_ints_ref().is_some()).unwrap_or(false) {
        if let Some(res) = try_int_list_builtin(name, &args, node, holes) { return res; }
        args[0] = args[0].materialize_ints();
    } else if args.get(0).map(|v| v.as_strs_ref().is_some()).unwrap_or(false) {
        if let Some(res) = try_str_list_builtin(name, &args, node, holes) { return res; }
        args[0] = args[0].materialize_ints();
    } else if args.get(0).map(|v| v.as_floats_ref().is_some()).unwrap_or(false) {
        if let Some(res) = try_float_list_builtin(name, &args, node, holes) { return res; }
        args[0] = args[0].materialize_ints();
    } else if args.get(0).map(|v| v.as_recs_ref().is_some()).unwrap_or(false) {
        if let Some(res) = try_recs_builtin(name, &args, node) { return res; }
        args[0] = args[0].materialize_ints();
    } else if args.get(0).map(|v| v.as_matrix_ref().is_some()).unwrap_or(false) {
        if let Some(res) = try_matrix_builtin(name, &args, node) { return res; }
        args[0] = args[0].materialize_ints();
    } else if args.get(0).map(|v| v.as_bytes_ref().is_some()).unwrap_or(false) {
        if let Some(res) = try_bytes_builtin(name, &args, node) { return res; }
    }
    for a in args.iter_mut().skip(1) {
        if a.as_ints_ref().is_some() || a.as_strs_ref().is_some() || a.as_floats_ref().is_some() || a.as_recs_ref().is_some() || a.as_matrix_ref().is_some() { *a = a.materialize_ints(); }
    }
    if let Some(res) = crate::stdlib::dispatch(name, &args, node, holes) { return res; }
    match name {
        "sum" => {
            need_args("sum", &args, 1, 1, node)?;
            let xs = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs; }
        { let other = __v; return Err(err("E_TYPE", format!("sum: list expected, got {}", other.type_name()), node)); }
    }
};
            let mut total: i128 = 0;
            let mut all_int = true;
            for x in xs.iter() {
                if let Some(i) = x.as_int() { total += i as i128; } else { all_int = false; break; }
            }
            if all_int { return Ok(int_or_num(total)); }
            let mut total = 0.0;
            for x in xs.iter() { total += as_num(x, node)?; }
            Ok(Value::Num(total))
        }
        "min" => {
            need_args("min", &args, 1, 1, node)?;
            let xs = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs; }
        { let other = __v; return Err(err("E_TYPE", format!("min: list expected, got {}", other.type_name()), node)); }
    }
};
            if xs.is_empty() { return Err(err("E_TYPE", "min: empty list", node)); }
            let mut best = &xs[0];
            for x in xs.iter().skip(1) { if cmp_values(x, best, node)? == std::cmp::Ordering::Less { best = x; } }
            Ok(best.clone())
        }
        "max" => {
            need_args("max", &args, 1, 1, node)?;
            let xs = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs; }
        { let other = __v; return Err(err("E_TYPE", format!("max: list expected, got {}", other.type_name()), node)); }
    }
};
            if xs.is_empty() { return Err(err("E_TYPE", "max: empty list", node)); }
            let mut best = &xs[0];
            for x in xs.iter().skip(1) { if cmp_values(x, best, node)? == std::cmp::Ordering::Greater { best = x; } }
            Ok(best.clone())
        }
        "sort" => {
            need_args("sort", &args, 1, 1, node)?;
            let xs = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs; }
        { let other = __v; return Err(err("E_TYPE", format!("sort: list expected, got {}", other.type_name()), node)); }
    }
};
            let all_num = xs.iter().all(|x| x.as_int().is_some() || x.as_num().is_some());
            let all_str = xs.iter().all(|x| x.as_str_ref().is_some());
            if !all_num && !all_str {
                return Err(err("E_TYPE", "sort: list must be all numbers or all strings", node));
            }
            let mut out = xs.to_vec();
            if all_str {
                out.sort_by(|a, b| {
    let __v = (a, b);
    '__m: {
        if let (Some(x), Some(y)) = (__v.0.as_str(), __v.1.as_str()) { break '__m x.cmp(&y); }
        break '__m std::cmp::Ordering::Equal;
    }
});
            } else if xs.iter().all(|x| x.as_int().is_some()) {
                out.sort_by(|a, b| {
    let __v = (a, b);
    '__m: {
        if let (Some(x), Some(y)) = (__v.0.as_int(), __v.1.as_int()) { break '__m x.cmp(&y); }
        break '__m std::cmp::Ordering::Equal;
    }
});
            } else {
                out.sort_by(|a, b| {
                    let (x, y) = (a.as_f64_unchecked(), b.as_f64_unchecked());
                    x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal)
                });
            }
            Ok(Value::list(out))
        }
        "sort_by" => {
            need_args("sort_by", &args, 2, 2, node)?;
            let xs = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs; }
        { let other = __v; return Err(err("E_TYPE", format!("sort_by: expects sort_by(xs, keyfn) — list expected as first argument, got {}", other.type_name()), node)); }
    }
};
            let f = &args[1];
            let mut keyed: Vec<(Value, Value)> = Vec::with_capacity(xs.len());
            for x in xs.iter() { keyed.push((apply_fn(f, x.clone(), node, holes)?, x.clone())); }
            let mut failed: Option<AilError> = None;
            keyed.sort_by(|a, b| match cmp_values(&a.0, &b.0, node) {
                Ok(o) => o,
                Err(e) => { if failed.is_none() { failed = Some(e); } std::cmp::Ordering::Equal }
            });
            if let Some(e) = failed { return Err(e); }
            Ok(Value::list(keyed.into_iter().map(|(_, v)| v).collect()))
        }
        "find" => {
            need_args("find", &args, 2, 2, node)?;
            let xs = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs; }
        { let other = __v; return Err(err("E_TYPE", format!("find: expects find(xs, fn) — list expected as first argument, got {}", other.type_name()), node)); }
    }
};
            if let Some(l) = args[1].as_lambda() {
                if l.params.len() == 1 && l.locals.is_empty() {
                    if let Some(be) = parse_bool_expr(&l.body, &l.params) {
                        if let Some(ps) = try_fast_pred_bool(&xs, &be) {
                            for (x, hit) in xs.iter().zip(ps.iter()) { if *hit { return Ok(x.clone()); } }
                            return Ok(Value::Nil);
                        }
                    }
                }
            }
            for x in xs.iter() { if apply_fn(&args[1], x.clone(), node, holes)?.truthy() { return Ok(x.clone()); } }
            Ok(Value::Nil)
        }
        "find_index" => {
            need_args("find_index", &args, 2, 2, node)?;
            let xs = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs; }
        { let other = __v; return Err(err("E_TYPE", format!("find_index: expects find_index(xs, fn) — list expected as first argument, got {}", other.type_name()), node)); }
    }
};
            if let Some(l) = args[1].as_lambda() {
                if l.params.len() == 1 && l.locals.is_empty() {
                    if let Some(be) = parse_bool_expr(&l.body, &l.params) {
                        if let Some(ps) = try_fast_pred_bool(&xs, &be) {
                            for (i, hit) in ps.iter().enumerate() { if *hit { return Ok(Value::Int(i as i64)); } }
                            return Ok(Value::Int(-1));
                        }
                    }
                }
            }
            for (i, x) in xs.iter().enumerate() { if apply_fn(&args[1], x.clone(), node, holes)?.truthy() { return Ok(Value::Int(i as i64)); } }
            Ok(Value::Int(-1))
        }
        "flat_map" => {
            need_args("flat_map", &args, 2, 2, node)?;
            let xs = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs; }
        { let other = __v; return Err(err("E_TYPE", format!("flat_map: expects flat_map(xs, fn) — list expected as first argument, got {}", other.type_name()), node)); }
    }
};
            let mut out = Vec::new();
            for x in xs.iter() {
                let __v = apply_fn(&args[1], x.clone(), node, holes)?;
                let flat = __v.materialize_ints();
                if let Some(ys) = flat.as_list() { out.extend(ys.iter().cloned()); } else { out.push(__v); }
            }
            Ok(Value::list(out))
        }
        "zip" => {
            need_args("zip", &args, 2, 2, node)?;
            let (a, b) = {
    let __v = (&args[0], &args[1]);
    '__m: {
        if let (Some(a), Some(b)) = (__v.0.as_list(), __v.1.as_list()) { break '__m (a, b); }
        return Err(err("E_TYPE", "zip: two lists expected", node));
    }
};
            let n = a.len().min(b.len());
            Ok(Value::list((0..n).map(|i| Value::list(vec![a[i].clone(), b[i].clone()])).collect()))
        }
        "uniq" => {
            need_args("uniq", &args, 1, 1, node)?;
            let xs = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs; }
        { let other = __v; return Err(err("E_TYPE", format!("uniq: list expected, got {}", other.type_name()), node)); }
    }
};
            let mut out: Vec<Value> = Vec::new();
            for x in xs.iter() { if !out.iter().any(|y| values_equal(y, x)) { out.push(x.clone()); } }
            Ok(Value::list(out))
        }
        "slice" => {
            need_args("slice", &args, 3, 3, node)?;
            let xs = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs; }
        { let other = __v; return Err(err("E_TYPE", format!("slice: list expected, got {}", other.type_name()), node)); }
    }
};
            let start = as_i64(&args[1]).ok_or_else(|| err("E_TYPE", "slice: start must be an integer", node))?;
            let end = as_i64(&args[2]).ok_or_else(|| err("E_TYPE", "slice: end must be an integer", node))?;
            let n = xs.len() as i64;
            let s = start.max(0).min(n) as usize;
            let e = end.max(0).min(n) as usize;
            Ok(Value::list(if s >= e { Vec::new() } else { xs[s..e].to_vec() }))
        }
        "replace" => {
            need_args("replace", &args, 3, 3, node)?;
            let s = as_str(&args[0], "replace", node)?;
            let from = as_str(&args[1], "replace", node)?;
            let to = as_str(&args[2], "replace", node)?;
            Ok(Value::str(s.replace(&from, &to)))
        }
        "count" => {
            need_args("count", &args, 2, 2, node)?;
            let xs = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs; }
        { let other = __v; return Err(err("E_TYPE", format!("count: list expected, got {}", other.type_name()), node)); }
    }
};
            Ok(Value::Int(xs.iter().filter(|x| values_equal(x, &args[1])).count() as i64))
        }
        "rev" => {
            need_args("rev", &args, 1, 1, node)?;
            let xs = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs; }
        { let other = __v; return Err(err("E_TYPE", format!("rev: list expected, got {}", other.type_name()), node)); }
    }
};
            let mut out = xs.to_vec();
            out.reverse();
            Ok(Value::list(out))
        }
        "attempt" => {
            need_args("attempt", &args, 2, 2, node)?;
            let thunk = &args[0];
            let handler = &args[1];
            match call_value(thunk, &[], node, holes) {
                Ok(v) => Ok(v),
                Err(e) => {
                    let mut m = BTreeMap::new();
                    m.insert("code".into(), Value::str(e.code.to_string()));
                    m.insert("msg".into(), Value::str(e.msg.clone()));
                    m.insert("node".into(), match &e.node { Some(n) => Value::str(n.clone()), None => Value::Nil });
                    m.insert("line".into(), match e.line { Some(l) => Value::Int(l as i64), None => Value::Nil });
                    m.insert("stack".into(), Value::list(e.stack.iter().map(|s| Value::str(s.clone())).collect()));
                    m.insert("data".into(), match &e.data {
                        Some(d) => crate::value::parse_json(d).unwrap_or_else(|_| Value::str(d.clone())),
                        None => Value::Nil,
                    });
                    call_value(handler, &[Value::map(m)], node, holes)
                }
            }
        }
        "verify" => {
            need_args("verify", &args, 2, 2, node)?;
            if args[0].truthy() { Ok(Value::Bool(true)) }
            else { Err(err("E_VERIFY", format!("verification failed: {}", args[1].display()), node)) }
        }
        "verify_eq" => {
            need_args("verify_eq", &args, 2, 3, node)?;
            if values_equal(&args[0], &args[1]) { Ok(Value::Bool(true)) }
            else {
                let label = if let Some(v) = args.get(2) {
                    if let Some(s) = v.as_str_ref() { s.to_string() }
                    else if let Some(m) = v.as_map_ref() { m.get("hint").and_then(|x| x.as_str_ref()).unwrap_or("").to_string() }
                    else { String::new() }
                } else { String::new() };
                let prefix = if label.is_empty() { String::new() } else { format!("{label}: ") };
                let act = args[0].to_json().unwrap_or_else(|_| args[0].display());
                let exp = args[1].to_json().unwrap_or_else(|_| args[1].display());
                Err(err("E_VERIFY", format!("verify_eq failed: {prefix}expected {exp}, got {act}"), node))
            }
        }
        "validate" => {
            need_args("validate", &args, 2, 2, node)?;
            let mut errs: Vec<String> = Vec::new();
            validate_value(&args[0], &args[1], "$", &mut errs);
            let mut m = BTreeMap::new();
            m.insert("ok".to_string(), Value::Bool(errs.is_empty()));
            m.insert("errors".to_string(), Value::list(errs.into_iter().map(|s| Value::str(s)).collect()));
            Ok(Value::map(m))
        }
        "gather" => {
            need_args("gather", &args, 1, 2, node)?;
            let thunks = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs; }
        { let other = __v; return Err(err("E_TYPE", format!("gather: expects gather([fn() => ...], {{on_error: ...}}) — list expected as first argument, got {}", other.type_name()), node)); }
    }
};
            let policy = if let Some(v) = args.get(1) {
                if let Some(s) = v.as_str_ref() { s.to_string() }
                else if let Some(m) = v.as_map_ref() {
                    match m.get("on_error") {
                        None => "fail".to_string(),
                        Some(x) => if let Some(s) = x.as_str_ref() { s.to_string() } else { return Err(err("E_TYPE", format!("gather: on_error must be a string, got {}", x.type_name()), node)); },
                    }
                } else { return Err(err("E_TYPE", format!("gather: opts must be a map, got {}", v.type_name()), node)); }
            } else { "fail".to_string() };
            if policy != "fail" && policy != "collect" {
                return Err(err("E_TYPE", format!("gather: unknown on_error policy `{policy}` (use \"fail\" or \"collect\")"), node));
            }
            let node_owned = node.to_string();
            let holes_owned = std::sync::Arc::new(holes.clone());
            let mut gjobs: Vec<Box<dyn FnOnce() -> Result<Value, AilError> + Send + 'static>> = Vec::with_capacity(thunks.len());
            for t in thunks.iter() {
                let t = t.clone();
                let node_owned = node_owned.clone();
                let holes_owned = std::sync::Arc::clone(&holes_owned);
                gjobs.push(Box::new(move || {
                    let node = node_owned.as_str();
                    let holes: &HashMap<String, Value> = &holes_owned;
                    let __v = &t;
                    if let Some(l) = __v.as_lambda() { if l.params.is_empty() { return call_value(&t, &[], node, holes); } }
                    if let Some(_) = __v.as_lambda() { return Err(err("E_TYPE", "gather: each item must be a zero-arg function like fn() => expr", node)); }
                    if let Some(_) = __v.as_native() { return call_value(&t, &[], node, holes); }
                    Ok(__v.clone())
                }));
            }
            let results: Vec<Result<Value, AilError>> = par::run(gjobs).into_iter()
                .map(|r| r.unwrap_or_else(|| Err(err("E_RUNTIME", "gather worker panicked", node))))
                .collect();
            if policy == "collect" {
                let mut out = Vec::with_capacity(results.len());
                for r in results {
                    let mut m = BTreeMap::new();
                    match r {
                        Ok(v) => { m.insert("ok".to_string(), Value::Bool(true)); m.insert("value".to_string(), v); }
                        Err(e) => {
                            m.insert("ok".to_string(), Value::Bool(false));
                            let mut em = BTreeMap::new();
                            em.insert("code".to_string(), Value::str(e.code.to_string()));
                            em.insert("msg".to_string(), Value::str(e.msg.clone()));
                            em.insert("node".to_string(), match &e.node { Some(n) => Value::str(n.clone()), None => Value::Nil });
                            m.insert("error".to_string(), Value::map(em));
                        }
                    }
                    out.push(Value::map(m));
                }
                Ok(Value::list(out))
            } else {
                let mut out = Vec::with_capacity(results.len());
                for r in results { out.push(r?); }
                Ok(Value::list(out))
            }
        }
        "transaction" => {
            need_args("transaction", &args, 2, 2, node)?;
            let actions = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs; }
        { let other = __v; return Err(err("E_TYPE", format!("transaction: expects transaction([fn() => ...], {{rollback: fn}}) — list expected as first argument, got {}", other.type_name()), node)); }
    }
};
            let rollback = if let Some(m) = args.get(1).and_then(|v| v.as_map_ref()) {
                match m.get("rollback") {
                    Some(r) if r.is_lambda() || r.is_native() || r.is_builtin() => Some(r.clone()),
                    Some(other) => return Err(err("E_TYPE", format!("transaction: rollback must be a function, got {}", other.type_name()), node)),
                    None => None,
                }
            } else {
                let other = &args[1];
                return Err(err("E_TYPE", format!("transaction: opts must be a map {{rollback: fn}}, got {}", other.type_name()), node));
            };
            let mut out = Vec::new();
            let mut failure: Option<AilError> = None;
            for a in actions.iter() {
                let res = {
    let __v = a;
    '__m: {
        if let Some(l) = __v.as_lambda() { if l.params.is_empty() { break '__m call_value(a, &[], node, holes); } }
        if let Some(_) = __v.as_lambda() { break '__m Err(err("E_TYPE", "transaction: each action must be a zero-arg function like fn() => expr", node)); }
        if let Some(_) = __v.as_native() { break '__m call_value(a, &[], node, holes); }
        { let other = __v; break '__m Ok(other.clone()); }
    }
};
                match res {
                    Ok(v) => out.push(v),
                    Err(e) => { failure = Some(e); break; }
                }
            }
            if let Some(e) = failure {
                if let Some(rb) = rollback {
                    let mut em = BTreeMap::new();
                    em.insert("code".to_string(), Value::str(e.code.to_string()));
                    em.insert("msg".to_string(), Value::str(e.msg.clone()));
                    em.insert("node".to_string(), match &e.node { Some(n) => Value::str(n.clone()), None => Value::Nil });
                    let em = Value::map(em);
                    let rb_res = if let Some(l) = rb.as_lambda() {
                        if l.params.is_empty() { call_value(&rb, &[], node, holes) }
                        else if l.params.len() == 1 { call_value(&rb, &[em], node, holes) }
                        else { Err(err("E_ARITY", "transaction: rollback must take 0 or 1 args", node)) }
                    } else if rb.is_native() || rb.is_builtin() {
                        match call_value(&rb, &[em.clone()], node, holes) {
                            Err(re) if re.code == "E_ARITY" => call_value(&rb, &[], node, holes),
                            other => other,
                        }
                    } else { Ok(Value::Nil) };
                    if let Err(rb_err) = rb_res {
                        return Err(err(rb_err.code, format!("transaction rollback failed after `{}`; rollback error: {}", e.msg, rb_err.msg), node));
                    }
                }
                return Err(e);
            }
            Ok(Value::list(out))
        }
        "len" => {
            need_args("len", &args, 1, 1, node)?;
            let n = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs.len(); }
        if let Some(m) = __v.as_map() { break '__m m.len(); }
        if let Some(s) = __v.as_str() { break '__m s.chars().count(); }
        { let other = __v; return Err(err("E_TYPE", format!("len: cannot take length of {}", other.type_name()), node)); }
    }
};
            Ok(Value::Int(n as i64))
        }
        "str" => { need_args("str", &args, 1, 1, node)?; Ok(Value::str(args[0].display())) }
        "type" => { need_args("type", &args, 1, 1, node)?; Ok(Value::str(args[0].type_name())) }
        "int" => {
            need_args("int", &args, 1, 1, node)?;
            {
    let __v = &args[0];
    '__m: {
        if let Some(i) = __v.as_int() { break '__m Ok(Value::Int(i)); }
        if let Some(n) = __v.as_num() { break '__m Ok(int_or_num(n.trunc() as i128)); }
        if let Some(s) = __v.as_str() { break '__m ({
                    let t = s.trim();
                    if let Ok(i) = t.parse::<i64>() { Ok(Value::Int(i)) }
                    else { t.parse::<f64>().map(|n| int_or_num(n.trunc() as i128)).map_err(|_| err("E_TYPE", format!("int: bad number: {s}"), node)) }
                }); }
        { let other = __v; break '__m Err(err("E_TYPE", format!("int: unexpected {}", other.type_name()), node)); }
    }
}
        }
        "count_lines" => {
            need_args("count_lines", &args, 1, 1, node)?;
            let s = as_str(&args[0], "count_lines", node)?;
            Ok(Value::Int(s.lines().filter(|l| !l.is_empty()).count() as i64))
        }
        "mkdir" => {
            need_args("mkdir", &args, 1, 1, node)?;
            let p = as_str(&args[0], "mkdir", node)?;
            crate::stdlib::sandbox_check_write(&p, node)?;
            std::fs::create_dir_all(&p).map_err(|e| err("E_IO", format!("mkdir {p}: {e}"), node))?;
            Ok(Value::str(p))
        }
        "read_file" => {
            need_args("read_file", &args, 1, 1, node)?;
            let p = as_str(&args[0], "read_file", node)?;
            crate::stdlib::sandbox_check_read(&p, node)?;
            std::fs::read_to_string(&p).map(|s| Value::str(s)).map_err(|e| err("E_IO", format!("read_file {p}: {e}"), node))
        }
        "write_file" => {
            need_args("write_file", &args, 2, 2, node)?;
            let p = as_str(&args[0], "write_file", node)?;
            crate::stdlib::sandbox_check_write(&p, node)?;
            let text = {
    let __v = &args[1];
    '__m: {
        if let Some(s) = __v.as_str() { break '__m s.as_str().to_string(); }
        { let v = __v; break '__m v.to_json().map_err(|e| err("E_TYPE", e, node))?; }
    }
};
            if let Some(parent) = std::path::Path::new(&p).parent() {
                if !parent.as_os_str().is_empty() { let _ = std::fs::create_dir_all(parent); }
            }
            std::fs::write(&p, text).map_err(|e| err("E_IO", format!("write_file {p}: {e}"), node))?;
            Ok(Value::str(p))
        }
        "parent" => {
            need_args("parent", &args, 1, 1, node)?;
            let p = as_str(&args[0], "parent", node)?;
            match std::path::Path::new(&p).parent() {
                Some(par) if !par.as_os_str().is_empty() => Ok(Value::str(par.to_string_lossy().to_string())),
                _ => Ok(Value::str(".")),
            }
        }
        "read_json" => {
            need_args("read_json", &args, 1, 1, node)?;
            let p = as_str(&args[0], "read_json", node)?;
            crate::stdlib::sandbox_check_read(&p, node)?;
            let text = std::fs::read_to_string(&p).map_err(|e| err("E_IO", format!("read_json {p}: {e}"), node))?;
            parse_json(&text).map_err(|e| err("E_TYPE", format!("read_json {p}: {e}"), node))
        }
        "write_json" => {
            need_args("write_json", &args, 2, 2, node)?;
            let p = as_str(&args[0], "write_json", node)?;
            crate::stdlib::sandbox_check_write(&p, node)?;
            let text = args[1].to_json().map_err(|e| err("E_TYPE", e, node))?;
            if let Some(parent) = std::path::Path::new(&p).parent() {
                if !parent.as_os_str().is_empty() { let _ = std::fs::create_dir_all(parent); }
            }
            std::fs::write(&p, text).map_err(|e| err("E_IO", format!("write_json {p}: {e}"), node))?;
            Ok(Value::str(p))
        }
        "file_exists" => {
            need_args("file_exists", &args, 1, 1, node)?;
            let p = as_str(&args[0], "file_exists", node)?;
            crate::stdlib::sandbox_check_read(&p, node)?;
            Ok(Value::Bool(std::path::Path::new(&p).exists()))
        }
        "glob" => {
            need_args("glob", &args, 1, 2, node)?;
            let pattern = as_str(&args[0], "glob", node)?;
            let mut root = String::new();
            if args.len() == 2 {
                if let Some(m) = args[1].as_map_ref() {
                    if let Some(r) = m.get("root").and_then(|v| v.as_str_ref()) { root = r.to_string(); }
                }
            }
            let base = if root.is_empty() { ".".to_string() } else { root.clone() };
            crate::stdlib::sandbox_check_read(&base, node)?;
            let mut entries = Vec::new();
            collect_entries(std::path::Path::new(&base), "", &mut entries).map_err(|e| err("E_IO", format!("glob {base}: {e}"), node))?;
            entries.sort();
            let mut out: Vec<String> = Vec::new();
            for rel in entries {
                if glob_match(&pattern, &rel) {
                    let full = if root.is_empty() { rel.clone() } else { std::path::Path::new(&root).join(&rel).to_string_lossy().to_string() };
                    out.push(full);
                }
            }
            Ok(Value::strs_from_strings(out))
        }
        "lines" => {
            need_args("lines", &args, 1, 1, node)?;
            let s = as_str(&args[0], "lines", node)?;
            Ok(Value::strs_from_str_iter(s.lines()))
        }
        "split" => {
            need_args("split", &args, 2, 2, node)?;
            let s = as_str(&args[0], "split", node)?;
            let sep = as_str(&args[1], "split", node)?;
            Ok(Value::strs_from_str_iter(s.split(&sep)))
        }
        "join" => {
            need_args("join", &args, 2, 2, node)?;
            let sep = as_str(&args[0], "join", node)?;
            {
    let __v = &args[1];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m Ok(Value::str(xs.iter().map(|v| v.display()).collect::<Vec<_>>().join(&sep))); }
        { let other = __v; break '__m Err(err("E_TYPE", format!("join: list expected, got {}", other.type_name()), node)); }
    }
}
        }
        "json" => { need_args("json", &args, 1, 1, node)?; Ok(Value::str(args[0].to_json().map_err(|e| err("E_TYPE", e, node))?)) }
        "parse_json" => {
            need_args("parse_json", &args, 1, 1, node)?;
            let s = as_str(&args[0], "parse_json", node)?;
            parse_json(&s).map_err(|e| err("E_TYPE", format!("parse_json: {e}"), node))
        }
        "map" => {
            need_args("map", &args, 2, 2, node)?;
            let xs = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs; }
        { let other = __v; return Err(err("E_TYPE", format!("map: expects map(xs, fn) — list expected as first argument, got {}", other.type_name()), node)); }
    }
};
            let f = &args[1];
            if let Some(l) = f.as_lambda() {
                if l.params.len() == 1 && l.locals.is_empty() {
                    if let Some(ne) = parse_num_expr(&l.body, &l.params) {
                        if let Some(out) = try_fast_map_num(&xs, &ne) { return Ok(Value::list(out)); }
                    }
                    // `map(xs, x => {k: expr, ...})` with a literal record body: compile each field
                    // once and build one flat Recs table (sorted keys, row-major values) instead of
                    // one boxed map per element.
                    if let Expr::Map(pairs) = &l.body {
                        if !pairs.is_empty() {
                            let mut sorted: Vec<&(Arc<String>, Expr)> = pairs.iter().collect();
                            sorted.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
                            let dup = sorted.windows(2).any(|w| w[0].0 == w[1].0);
                            if !dup {
                                let mut fprotos: Vec<Arc<Proto>> = Vec::with_capacity(sorted.len());
                                let mut ok = true;
                                for (_, e) in &sorted {
                                    match compile_lambda(&l.params, &[], e, &l.globals, None, &[]) {
                                        Some(p) => fprotos.push(Arc::new(p)),
                                        None => { ok = false; break; }
                                    }
                                }
                                if ok {
                                    let keys: Vec<Arc<String>> = sorted.iter().map(|(k, _)| k.clone()).collect();
                                    let ncols = keys.len();
                                    let mut flat: Vec<Value> = Vec::with_capacity(xs.len().saturating_mul(ncols));
                                    let mut stack: Vec<Value> = Vec::with_capacity(16);
                                    let mut failure: Option<AilError> = None;
                                    'rows: for x in xs.iter() {
                                        for fp in &fprotos {
                                            match run_proto_stack(fp, &l, std::slice::from_ref(x), &mut stack, node, holes) {
                                                Ok(v) => flat.push(v),
                                                Err(e) => { failure = Some(e); break 'rows; }
                                            }
                                        }
                                    }
                                    if let Some(e) = failure { return Err(e); }
                                    return Ok(Value::recs(keys, flat));
                                }
                            }
                        }
                    }
                }
                if let Some(proto) = &l.proto {
                    if l.params.len() == 1 {
                        let mut stack: Vec<Value> = Vec::with_capacity(16);
                        let mut out = Vec::with_capacity(xs.len());
                        for x in xs.iter() {
                            out.push(run_proto_stack(proto, &l, &[x.clone()], &mut stack, node, holes)?);
                        }
                        return Ok(Value::list(out));
                    }
                }
            }
            let mut out = Vec::with_capacity(xs.len());
            for x in xs.iter() { out.push(apply_fn(f, x.clone(), node, holes)?); }
            Ok(Value::list(out))
        }
        "all" => {
            need_args("all", &args, 2, 2, node)?;
            let xs = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs; }
        { let other = __v; return Err(err("E_TYPE", format!("all: expects all(xs, fn) — list expected as first argument, got {}", other.type_name()), node)); }
    }
};
            let f = &args[1];
            if let Some(l) = f.as_lambda() {
                if l.params.len() == 1 && l.locals.is_empty() {
                    if let Some(be) = parse_bool_expr(&l.body, &l.params) {
                        if let Some(ps) = try_fast_pred_bool(&xs, &be) { return Ok(Value::Bool(ps.iter().all(|b| *b))); }
                    }
                }
            }
            for x in xs.iter() { if !apply_fn(f, x.clone(), node, holes)?.truthy() { return Ok(Value::Bool(false)); } }
            Ok(Value::Bool(true))
        }
        "any" => {
            need_args("any", &args, 2, 2, node)?;
            let xs = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs; }
        { let other = __v; return Err(err("E_TYPE", format!("any: expects any(xs, fn) — list expected as first argument, got {}", other.type_name()), node)); }
    }
};
            let f = &args[1];
            if let Some(l) = f.as_lambda() {
                if l.params.len() == 1 && l.locals.is_empty() {
                    if let Some(be) = parse_bool_expr(&l.body, &l.params) {
                        if let Some(ps) = try_fast_pred_bool(&xs, &be) { return Ok(Value::Bool(ps.iter().any(|b| *b))); }
                    }
                }
            }
            for x in xs.iter() { if apply_fn(f, x.clone(), node, holes)?.truthy() { return Ok(Value::Bool(true)); } }
            Ok(Value::Bool(false))
        }
        "filter" => {
            need_args("filter", &args, 2, 2, node)?;
            let xs = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs; }
        { let other = __v; return Err(err("E_TYPE", format!("filter: expects filter(xs, fn) — list expected as first argument, got {}", other.type_name()), node)); }
    }
};
            let f = &args[1];
            if let Some(l) = f.as_lambda() {
                if l.params.len() == 1 && l.locals.is_empty() {
                    if let Some(be) = parse_bool_expr(&l.body, &l.params) {
                        if let Some(out) = try_fast_filter_bool(&xs, &be) { return Ok(Value::list(out)); }
                    }
                }
                if let Some(proto) = &l.proto {
                    if l.params.len() == 1 {
                        let mut stack: Vec<Value> = Vec::with_capacity(16);
                        let mut out = Vec::new();
                        for x in xs.iter() {
                            if run_proto_stack(proto, &l, &[x.clone()], &mut stack, node, holes)?.truthy() { out.push(x.clone()); }
                        }
                        return Ok(Value::list(out));
                    }
                }
            }
            let mut out = Vec::new();
            for x in xs.iter() { if apply_fn(f, x.clone(), node, holes)?.truthy() { out.push(x.clone()); } }
            Ok(Value::list(out))
        }
        "fold" => {
            need_args("fold", &args, 3, 3, node)?;
            let xs = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs; }
        { let other = __v; return Err(err("E_TYPE", format!("fold: expects fold(xs, init, fn) — list expected as first argument, got {}", other.type_name()), node)); }
    }
};
            let f = args[2].clone();
            let mut acc = args[1].clone();
            let mut fold_stack: Vec<Value> = Vec::with_capacity(16);
            // Specialization: a numeric binary-op lambda over two params compiles to a native loop.
            if let Some(l) = f.as_lambda() {
                if l.params.len() == 2 && l.locals.is_empty() {
                    if let Some(op) = simple_binop(&l.body, &l.params[0], &l.params[1]) {
                        if let Some(start) = acc.as_int() {
                            if xs.iter().all(|x| x.as_int().is_some()) {
                                if op == "+" {
                                    let mut total: i128 = start as i128;
                                    for x in xs.iter() { if let Some(i) = x.as_int() { total += i as i128; } }
                                    return Ok(int_or_num(total));
                                }
                                let mut a = start;
                                let mut ok = true;
                                for x in xs.iter() {
                                    let b = {
    let __v = x;
    '__m: {
        if let Some(i) = __v.as_int() { break '__m i; }
        unreachable!();
    }
};
                                    a = match op {
                                        "-" => match a.checked_sub(b) { Some(v) => v, None => { ok = false; break; } },
                                        "*" => match a.checked_mul(b) { Some(v) => v, None => { ok = false; break; } },
                                        "/" => {
                                            if b == 0 { return Err(err("E_TYPE", "division by zero", node)); }
                                            match a.checked_rem(b) {
                                                Some(0) => match a.checked_div(b) { Some(v) => v, None => { ok = false; break; } },
                                                _ => { ok = false; break; }
                                            }
                                        }
                                        "%" => {
                                            if b == 0 { return Err(err("E_TYPE", "division by zero", node)); }
                                            a % b
                                        }
                                        _ => { ok = false; break; }
                                    };
                                }
                                if ok { return Ok(Value::Int(a)); }
                            }
                        }
                        if let Some(start) = acc.as_num() {
                            let mut a = start;
                            let mut all_num = true;
                            for x in xs.iter() {
                                let b = match x.as_num() { Some(n) => n, None => { all_num = false; break; } };
                                a = match op {
                                    "+" => a + b, "-" => a - b, "*" => a * b,
                                    "/" => { if b == 0.0 { return Err(err("E_TYPE", "division by zero", node)); } a / b }
                                    "%" => { if b == 0.0 { return Err(err("E_TYPE", "division by zero", node)); } a % b }
                                    _ => a + b,
                                };
                            }
                            if all_num { return Ok(Value::Num(a)); }
                        }
                    }
                }
            }
            if let Some(l) = f.as_lambda() {
                if l.params.len() == 2 && l.locals.is_empty() {
                    if let (Some(start), Some(ne)) = (acc.as_int(), parse_num_expr(&l.body, &l.params)) {
                        let mut fa = start as i128;
                        let mut ok = true;
                        for x in xs.iter() {
                            let xv = match x.as_int() { Some(i) => i as i128, None => { ok = false; break; } };
                            match eval_num_expr(&ne, &[fa, xv]) {
                                Some(v) => fa = v,
                                None => { ok = false; break; }
                            }
                        }
                        if ok { return Ok(Value::Int(fa as i64)); }
                    }
                }
            }
            for x in xs.iter() {
                crate::stdlib::check_cancel(node)?;
                {
    let __v = &f;
    '__m: {
        if let Some(l) = __v.as_lambda() { break '__m ({
                        let a = std::mem::replace(&mut acc, Value::Nil);
                        if let Some(proto) = &l.proto {
                            acc = run_proto_stack(proto, &l, &[a, x.clone()], &mut fold_stack, node, holes)?;
                        } else {
                            acc = call_lambda(&l, &[a, x.clone()], node, holes)?;
                        }
                    }); }
        if let Some(f) = __v.as_native() { break '__m ({
                        let a = std::mem::replace(&mut acc, Value::Nil);
                        acc = native_call(&f, &[a, x.clone()], node)?;
                    }); }
        if let Some(b) = __v.as_builtin() { break '__m (acc = call_builtin(b.as_str(), vec![acc, x.clone()], node, holes)?); }
        { let other = __v; return Err(err("E_TYPE", format!("fold: expected a function, got {}", other.type_name()), node)); }
    }
}
            }
            Ok(acc)
        }
        "range" => {
            need_args("range", &args, 1, 2, node)?;
            if let (Some(start), Some(end)) = (
                if args.len() == 1 { Some(0) } else { as_i64(&args[0]) },
                as_i64(&args[args.len() - 1]),
            ) {
                let diff = if end > start { end as i128 - start as i128 } else { 0 };
                if diff > 0 && diff <= 50_000_000 {
                    let n = diff as usize;
                    let mut out: Vec<i64> = Vec::with_capacity(n);
                    unsafe {
                        let p = out.as_mut_ptr();
                        for off in 0..n { p.add(off).write(start + off as i64); }
                        out.set_len(n);
                    }
                    return Ok(Value::ints(out));
                }
                let cap = if end > start { ((end - start) as usize).min(50_000_000) } else { 0 };
                let mut out: Vec<i64> = Vec::with_capacity(cap);
                let mut i = start;
                while i < end { out.push(i); i += 1; }
                return Ok(Value::ints(out));
            }
            let (start, end) = if args.len() == 1 { (0.0, as_num(&args[0], node)?) } else { (as_num(&args[0], node)?, as_num(&args[1], node)?) };
            let diff = if end > start { end - start } else { 0.0 };
            if diff > 0.0 && diff <= 50_000_000.0 {
                let n = diff.ceil() as usize;
                let mut out: Vec<Value> = Vec::with_capacity(n);
                unsafe {
                    let p = out.as_mut_ptr();
                    let mut i = start;
                    for off in 0..n { if i >= end { out.set_len(off); return Ok(Value::list(out)); } p.add(off).write(Value::Num(i)); i += 1.0; }
                    out.set_len(n);
                }
                return Ok(Value::list(out));
            }
            let cap = if end > start { ((end - start).ceil() as usize).min(50_000_000) } else { 0 };
            let mut out = Vec::with_capacity(cap);
            let mut i = start;
            while i < end { out.push(Value::Num(i)); i += 1.0; }
            Ok(Value::list(out))
        }
        "get" => {
            need_args("get", &args, 2, 2, node)?;
            {
    let __v = (&args[0], &args[1]);
    '__m: {
        if let (Some(m), Some(k)) = (__v.0.as_map(), __v.1.as_str()) { break '__m Ok(m.get(k.as_str()).cloned().unwrap_or(Value::Nil)); }
        if let (Some(xs), i) = (__v.0.as_list(), __v.1) { if i.as_int().is_some() || i.as_num().is_some() { break '__m ({
                    let idx = {
    let __v = i;
    '__idx: {
        if let Some(i) = __v.as_int() { break '__idx i as isize; }
        if let Some(n) = __v.as_num() { break '__idx n as isize; }
        break '__idx 0;
    }
};
                    if idx < 0 || idx as usize >= xs.len() { Ok(Value::Nil) } else { Ok(xs[idx as usize].clone()) }
                }); } }
        { let other = __v.0; break '__m Err(err("E_TYPE", format!("get: cannot index {}", other.type_name()), node)); }
    }
}
        }
        "keys" => {
            need_args("keys", &args, 1, 1, node)?;
            {
    let __v = &args[0];
    '__m: {
        if let Some(m) = __v.as_map() { break '__m Ok(Value::list(m.iter().map(|(k, _)| Value::str(k.clone())).collect())); }
        { let other = __v; break '__m Err(err("E_TYPE", format!("keys: map expected, got {}", other.type_name()), node)); }
    }
}
        }
        "has" => {
            need_args("has", &args, 2, 2, node)?;
            {
    let __v = (&args[0], &args[1]);
    '__m: {
        if let (Some(m), Some(k)) = (__v.0.as_map(), __v.1.as_str()) { break '__m Ok(Value::Bool(m.contains_key(k.as_str()))); }
        if let (Some(xs), i) = (__v.0.as_list(), __v.1) { if i.as_int().is_some() || i.as_num().is_some() { break '__m ({
                    let idx = {
    let __v = i;
    '__idx: {
        if let Some(i) = __v.as_int() { break '__idx i; }
        if let Some(n) = __v.as_num() { break '__idx n as i64; }
        break '__idx -1;
    }
};
                    Ok(Value::Bool(idx >= 0 && (idx as usize) < xs.len()))
                }); } }
        { let other = __v.0; break '__m Err(err("E_TYPE", format!("has: cannot test {}", other.type_name()), node)); }
    }
}
        }
        "put" => {
            need_args("put", &args, 3, 3, node)?;
            let m = {
    let __v = &args[0];
    '__m: {
        if let Some(m) = __v.as_map_ref() { break '__m m; }
        { let other = __v; return Err(err("E_TYPE", format!("put: expects put(map, key, value) — map expected as first argument, got {}", other.type_name()), node)); }
    }
};
            let k = {
    let __v = &args[1];
    '__m: {
        if let Some(k) = __v.as_str() { break '__m k; }
        { let other = __v; return Err(err("E_TYPE", format!("put: key must be a string, got {}", other.type_name()), node)); }
    }
};
            Ok(Value::Map(Arc::new(m.put_entry(k, args[2].clone()))))
        }
        "merge" => {
            if args.len() < 2 {
                return Err(err("E_ARITY", format!("merge: expects merge(m1, m2, ...) — at least 2 maps, got {}", args.len()), node));
            }
            let mut out = BTreeMap::new();
            for (i, a) in args.iter().enumerate() {
                {
    let __v = a;
    '__m: {
        if let Some(m) = __v.as_map() { break '__m ({ for (k, v) in m.iter() { out.insert(k.as_str().to_string(), v.clone()); } }); }
        { let other = __v; return Err(err("E_TYPE", format!("merge: map expected as argument {}, got {}", i + 1, other.type_name()), node)); }
    }
}
            }
            Ok(Value::map(out))
        }
        "entries" => {
            need_args("entries", &args, 1, 1, node)?;
            {
    let __v = &args[0];
    '__m: {
        if let Some(m) = __v.as_map() { break '__m Ok(Value::list(m.iter().map(|(k, v)| Value::list(vec![Value::str(k.clone()), v.clone()])).collect())); }
        { let other = __v; break '__m Err(err("E_TYPE", format!("entries: map expected, got {}", other.type_name()), node)); }
    }
}
        }
        "values" => {
            need_args("values", &args, 1, 1, node)?;
            {
    let __v = &args[0];
    '__m: {
        if let Some(m) = __v.as_map() { break '__m Ok(Value::list(m.iter().map(|(_, v)| v.clone()).collect())); }
        if let Some(xs) = __v.as_list() { break '__m Ok(Value::List(xs.clone())); }
        { let other = __v; break '__m Err(err("E_TYPE", format!("values: map or list expected, got {}", other.type_name()), node)); }
    }
}
        }
        "get_or" => {
            need_args("get_or", &args, 3, 3, node)?;
            {
    let __v = &args[0];
    '__m: {
        if let Some(m) = __v.as_map() { break '__m ({
    let __v = &args[1];
    '__key: {
        if let Some(k) = __v.as_str() { break '__key Ok(m.get(k.as_str()).cloned().unwrap_or_else(|| args[2].clone())); }
        { let other = __v; break '__key Err(err("E_TYPE", format!("get_or: key must be a string, got {}", other.type_name()), node)); }
    }
}); }
        { let other = __v; break '__m Err(err("E_TYPE", format!("get_or: expects get_or(map, key, default) — map expected as first argument, got {}", other.type_name()), node)); }
    }
}
        }
        "update" => {
            need_args("update", &args, 4, 4, node)?;
            let mut m = {
    let __v = &args[0];
    '__m: {
        if let Some(m) = __v.as_map() { break '__m m.to_btreemap(); }
        { let other = __v; return Err(err("E_TYPE", format!("update: expects update(map, key, default, fn) — map expected as first argument, got {}", other.type_name()), node)); }
    }
};
            let k = {
    let __v = &args[1];
    '__m: {
        if let Some(k) = __v.as_str() { break '__m k.clone(); }
        { let other = __v; return Err(err("E_TYPE", format!("update: key must be a string, got {}", other.type_name()), node)); }
    }
};
            let old = m.get(k.as_str()).cloned().unwrap_or_else(|| args[2].clone());
            let newv = call_value(&args[3], &[old], node, holes)?;
            m.insert(k.as_str().to_string(), newv);
            Ok(Value::map(m))
        }
        "stop" | "continue" => {
            need_args(name, &args, 1, 1, node)?;
            let key = if name == "stop" { "__ail_stop__" } else { "__ail_continue__" };
            let mut m = BTreeMap::new();
            m.insert(key.to_string(), args[0].clone());
            Ok(Value::map(m))
        }
        "fold_while" => {
            if args.len() != 3 && args.len() != 4 {
                return Err(err("E_ARITY", format!("fold_while: expects fold_while(xs, init, fn) or fold_while(xs, init, pred, fn) — got {} args", args.len()), node));
            }
            let xs = {
    let __v = &args[0];
    '__m: {
        if let Some(xs) = __v.as_list() { break '__m xs; }
        { let other = __v; return Err(err("E_TYPE", format!("fold_while: expects fold_while(xs, init, fn) — list expected as first argument, got {}", other.type_name()), node)); }
    }
};
            let mut acc = args[1].clone();
            if args.len() == 3 {
                let f = &args[2];
                for x in xs.iter() {
                    crate::stdlib::check_cancel(node)?;
                    let next = call_value(f, &[acc.clone(), x.clone()], node, holes)?;
                    if let Some(m) = next.as_map_ref() {
                        if m.len() == 1 && m.contains_key("__ail_stop__") { return Ok(m["__ail_stop__"].clone()); }
                        if m.len() == 1 && m.contains_key("__ail_continue__") { acc = m["__ail_continue__"].clone(); continue; }
                    }
                    if next.is_nil() { break; }
                    acc = next;
                }
            } else {
                let pred = &args[2];
                let f = &args[3];
                for x in xs.iter() {
                    crate::stdlib::check_cancel(node)?;
                    let keep = call_value(pred, &[acc.clone(), x.clone()], node, holes)?;
                    if !keep.truthy() { break; }
                    let next = call_value(f, &[acc.clone(), x.clone()], node, holes)?;
                    if let Some(m) = next.as_map_ref() {
                        if m.len() == 1 && m.contains_key("__ail_stop__") { return Ok(m["__ail_stop__"].clone()); }
                        if m.len() == 1 && m.contains_key("__ail_continue__") { acc = m["__ail_continue__"].clone(); continue; }
                    }
                    if next.is_nil() { break; }
                    acc = next;
                }
            }
            Ok(acc)
        }
        "loop_while" => {
            need_args("loop_while", &args, 3, 3, node)?;
            if let Some(v) = try_loop_while_fast(&args, node, holes)? { return Ok(v); }
            loop_while_finish(args[0].clone(), &args[1], &args[2], node, holes)
        }
        "print" => {
            println!("{}", args.iter().map(|v| v.display()).collect::<Vec<_>>().join(""));
            Ok(Value::Nil)
        }
        "join_path" => {
            need_args("join_path", &args, 2, 2, node)?;
            let a = as_str(&args[0], "join_path", node)?;
            let b = as_str(&args[1], "join_path", node)?;
            Ok(Value::str(std::path::Path::new(&a).join(b).to_string_lossy().to_string()))
        }
        "http_get" => {
            need_args("http_get", &args, 1, 2, node)?;
            let url = as_str(&args[0], "http_get", node)?;
            curl_request("GET", &url, None, node)
        }
        "http_post" => {
            need_args("http_post", &args, 2, 2, node)?;
            let url = as_str(&args[0], "http_post", node)?;
            let body = as_str(&args[1], "http_post", node)?;
            curl_request("POST", &url, Some(&body), node)
        }
        "sh" => {
            need_args("sh", &args, 1, 1, node)?;
            let cmd = as_str(&args[0], "sh", node)?;
            crate::stdlib::sandbox_check_shell(&cmd, node)?;
            let out = shell_command(&cmd).output().map_err(|e| err("E_IO", format!("sh: {e}"), node))?;
            let mut m = BTreeMap::new();
            m.insert("code".into(), Value::Int(out.status.code().unwrap_or(-1) as i64));
            m.insert("out".into(), Value::str(String::from_utf8_lossy(&out.stdout).to_string()));
            m.insert("err".into(), Value::str(String::from_utf8_lossy(&out.stderr).to_string()));
            Ok(Value::map(m))
        }
        "exec" => {
            need_args("exec", &args, 1, 2, node)?;
            let prog = as_str(&args[0], "exec", node)?;
            crate::stdlib::sandbox_check_exec(&prog, node)?;
            let mut cmd = Command::new(&prog);
            if args.len() == 2 {
                if let Some(xs) = args[1].as_list_ref() {
                    for x in xs.iter() { cmd.arg(x.display()); }
                } else {
                    return Err(err("E_TYPE", "exec: args must be a list", node));
                }
            }
            let out = cmd.output().map_err(|e| err("E_IO", format!("exec {prog}: {e}"), node))?;
            let mut m = BTreeMap::new();
            m.insert("code".into(), Value::Int(out.status.code().unwrap_or(-1) as i64));
            m.insert("out".into(), Value::str(String::from_utf8_lossy(&out.stdout).to_string()));
            m.insert("err".into(), Value::str(String::from_utf8_lossy(&out.stderr).to_string()));
            Ok(Value::map(m))
        }
        "sleep_ms" => {
            need_args("sleep_ms", &args, 1, 1, node)?;
            let ms = as_num(&args[0], node)? as u64;
            crate::stdlib::sleep_cancellable(ms, node)?;
            Ok(Value::Nil)
        }
        "trim" => { need_args("trim", &args, 1, 1, node)?; Ok(Value::str(as_str(&args[0], "trim", node)?.trim().to_string())) }
        "upper" => { need_args("upper", &args, 1, 1, node)?; Ok(Value::str(as_str(&args[0], "upper", node)?.to_uppercase())) }
        "lower" => { need_args("lower", &args, 1, 1, node)?; Ok(Value::str(as_str(&args[0], "lower", node)?.to_lowercase())) }
        "contains" => {
            need_args("contains", &args, 2, 2, node)?;
            let s = as_str(&args[0], "contains", node)?;
            let sub = as_str(&args[1], "contains", node)?;
            Ok(Value::Bool(s.contains(&sub)))
        }
        "startswith" => {
            need_args("startswith", &args, 2, 2, node)?;
            Ok(Value::Bool(as_str(&args[0], "startswith", node)?.starts_with(&as_str(&args[1], "startswith", node)?)))
        }
        "endswith" => {
            need_args("endswith", &args, 2, 2, node)?;
            Ok(Value::Bool(as_str(&args[0], "endswith", node)?.ends_with(&as_str(&args[1], "endswith", node)?)))
        }
        "env" => {
            need_args("env", &args, 1, 2, node)?;
            let name = as_str(&args[0], "env", node)?;
            crate::stdlib::sandbox_check_env(&name, node)?;
            match std::env::var(&name) {
                Ok(v) => Ok(Value::str(v)),
                Err(_) => {
                    if args.len() == 2 { Ok(args[1].clone()) } else { Ok(Value::Nil) }
                }
            }
        }
        "cwd" => {
            need_args("cwd", &args, 0, 0, node)?;
            let p = std::env::current_dir().map_err(|e| err("E_IO", format!("cwd: {e}"), node))?;
            Ok(Value::str(p.to_string_lossy().to_string()))
        }
        "now" => { need_args("now", &args, 0, 0, node)?; Ok(Value::Num(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0))) }
        other => Err(err("E_RUNTIME", format!("unknown builtin: {other}"), node)),
    }
}

fn curl_request(method: &str, url: &str, body: Option<&str>, node: &str) -> Result<Value, AilError> {
    if let Some(rest) = url.split("://").nth(1) {
        let hostport = rest.split('/').next().unwrap_or(rest);
        let (h, p) = match hostport.rsplit_once(':') {
            Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => (h, p.parse::<u16>().unwrap_or(0)),
            _ => (hostport, if url.starts_with("https://") { 443 } else { 80 }),
        };
        crate::stdlib::sandbox_check_net(h, p, node)?;
    }
    let mut cmd = Command::new("curl");
    cmd.args(["-sS", "-L", "--max-time", "30", "-X", method, "-w", "\n%{http_code}"]);
    if let Some(b) = body { cmd.args(["-d", b]); }
    cmd.arg(url);
    let out = cmd.output().map_err(|e| err("E_IO", format!("curl not available: {e}"), node))?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let (resp_body, status) = match text.rfind('\n') {
        Some(i) => (&text[..i], text[i + 1..].trim().parse::<i64>().unwrap_or(0)),
        None => ("", 0),
    };
    if status == 0 && !out.status.success() {
        return Err(err("E_IO", format!("{} {url} failed: {}", method, String::from_utf8_lossy(&out.stderr).trim()), node));
    }
    let mut m = BTreeMap::new();
    m.insert("status".into(), Value::Int(status));
    m.insert("body".into(), Value::str(resp_body.to_string()));
    m.insert("body_bytes".into(), Value::bytes(resp_body.as_bytes().to_vec()));
    Ok(Value::map(m))
}

// ---------- glob helpers ----------
fn collect_entries(dir: &std::path::Path, prefix: &str, out: &mut Vec<String>) -> std::io::Result<()> {
    if !dir.exists() { return Ok(()); }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
        let path = entry.path();
        if path.is_dir() {
            out.push(rel.clone());
            collect_entries(&path, &rel, out)?;
        } else {
            out.push(rel);
        }
    }
    Ok(())
}

fn seg_match(pat: &str, s: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = s.chars().collect();
    let (mut pi, mut ti, mut star, mut mark) = (0usize, 0usize, None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) { pi += 1; ti += 1; }
        else if pi < p.len() && p[pi] == '*' { star = Some(pi); mark = ti; pi += 1; }
        else if let Some(sp) = star { pi = sp + 1; mark += 1; ti = mark; }
        else { return false; }
    }
    while pi < p.len() && p[pi] == '*' { pi += 1; }
    pi == p.len()
}

fn glob_match(pattern: &str, path: &str) -> bool {
    let p: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let s: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    fn rec(p: &[&str], s: &[&str]) -> bool {
        if p.is_empty() { return s.is_empty(); }
        if p[0] == "**" { return rec(&p[1..], s) || (!s.is_empty() && rec(p, &s[1..])); }
        if s.is_empty() { return false; }
        if seg_match(p[0], s[0]) { rec(&p[1..], &s[1..]) } else { false }
    }
    rec(&p, &s)
}

/// Public runtime facade used by AOT-generated code.
#[allow(dead_code)] // facade for AOT-generated programs; not called by the interpreter binary itself
pub mod rt {
    /// Direct call into the embedded stdlib dispatch for hot builtins (no call_builtin tag
    /// probes, no Vec allocation): the codegen only emits these for fixed-arity stdlib names.
    fn hot_call(name: &str, args: &[super::Value], node: &str) -> Result<super::Value, super::AilError> {
        match crate::stdlib::dispatch(name, args, node, &std::collections::HashMap::new()) {
            Some(r) => r,
            None => super::call_builtin(name, args.to_vec(), node, &std::collections::HashMap::new()),
        }
    }
    #[inline]
    pub fn hot1(name: &str, a: super::Value, node: &str) -> Result<super::Value, super::AilError> { hot_call(name, &[a], node) }
    #[inline]
    pub fn hot2(name: &str, a: super::Value, b: super::Value, node: &str) -> Result<super::Value, super::AilError> { hot_call(name, &[a, b], node) }
    #[inline]
    pub fn hot3(name: &str, a: super::Value, b: super::Value, c: super::Value, node: &str) -> Result<super::Value, super::AilError> { hot_call(name, &[a, b, c], node) }
    #[inline]
    pub fn task_cancelled() -> bool { crate::stdlib::task_cancelled() }
    pub fn cancel_error(node: &str) -> AilError { crate::stdlib::cancel_error(node) }
    pub fn fast_keep(v: Option<i128>) -> Option<i128> {
        v.filter(|x| *x >= i64::MIN as i128 && *x <= i64::MAX as i128)
    }
    pub fn fast_add(a: i128, b: i128) -> Option<i128> { fast_keep(a.checked_add(b)) }
    pub fn fast_sub(a: i128, b: i128) -> Option<i128> { fast_keep(a.checked_sub(b)) }
    pub fn fast_mul(a: i128, b: i128) -> Option<i128> { fast_keep(a.checked_mul(b)) }
    pub fn fast_rem(a: i128, b: i128) -> Option<i128> { if b == 0 { None } else { fast_keep(a.checked_rem(b)) } }
    pub fn fast_fdiv(a: f64, b: f64) -> Option<f64> { if b == 0.0 { None } else { Some(a / b) } }
    pub fn fast_frem(a: f64, b: f64) -> Option<f64> { if b == 0.0 { None } else { Some(a % b) } }
    /// Length of a loop state that is an int list, float list or ordinary list.
    pub fn lw_len(v: &Value) -> Option<usize> {
        if let Some(xs) = v.as_ints_ref() { Some(xs.len()) }
        else if let Some(xs) = v.as_floats_ref() { Some(xs.len()) }
        else { v.as_list_ref().map(|xs| xs.len()) }
    }
    /// Slot `k` of an int list, float list or ordinary list as a fresh Value.
    pub fn lw_slot(v: &Value, k: usize) -> Option<Value> {
        if let Some(xs) = v.as_ints_ref() { return xs.get(k).map(|x| Value::Int(*x)); }
        if let Some(xs) = v.as_floats_ref() { return xs.get(k).map(|x| Value::Num(*x)); }
        v.as_list_ref().and_then(|xs| xs.get(k).cloned())
    }
    pub fn fast_neg(a: i128) -> Option<i128> { fast_keep(a.checked_neg()) }
    pub fn ensure_list(v: Value) -> Value { v.materialize_ints() }
    pub fn key_get(lock: &std::sync::OnceLock<std::sync::Arc<String>>, s: &str) -> std::sync::Arc<String> {
        lock.get_or_init(|| std::sync::Arc::new(s.to_string())).clone()
    }
    pub fn keys_get(lock: &std::sync::OnceLock<std::sync::Arc<Vec<std::sync::Arc<String>>>>, keys: &[&str]) -> std::sync::Arc<Vec<std::sync::Arc<String>>> {
        lock.get_or_init(|| std::sync::Arc::new(keys.iter().map(|k| std::sync::Arc::new(k.to_string())).collect())).clone()
    }
    pub fn fdiv(a: f64, b: f64, node: &str) -> Result<f64, AilError> {
        if b == 0.0 { Err(AilError::new("E_TYPE", "division by zero").with_node(node)) } else { Ok(a / b) }
    }
    pub fn frem(a: f64, b: f64, node: &str) -> Result<f64, AilError> {
        if b == 0.0 { Err(AilError::new("E_TYPE", "division by zero").with_node(node)) } else { Ok(a % b) }
    }
    pub fn fold_floats<F>(xs: &Value, init: &Value, f: F) -> Result<Option<Value>, AilError>
    where F: Fn(f64, f64) -> Result<f64, AilError> {
        let fs = match xs.as_floats_ref() { Some(v) => v, None => return Ok(None) };
        let start = if let Some(n) = init.as_num() { n } else if let Some(i) = init.as_int() { i as f64 } else { return Ok(None) };
        let mut acc = start;
        for x in fs.iter().copied() { acc = f(acc, x)?; }
        Ok(Some(Value::Num(acc)))
    }
    pub fn index_int(v: Value, n: i64, node: &str) -> Result<Value, AilError> {
        let idx = n as isize;
        if let Some(xs) = v.as_list_ref() {
            if idx < 0 || idx as usize >= xs.len() { return Err(AilError::new("E_INDEX", format!("index {n} out of range (len {})", xs.len())).with_node(node)); }
            return Ok(xs[idx as usize].clone());
        }
        if let Some(xs) = v.as_ints_ref() {
            if idx < 0 || idx as usize >= xs.len() { return Err(AilError::new("E_INDEX", format!("index {n} out of range (len {})", xs.len())).with_node(node)); }
            return Ok(Value::Int(xs[idx as usize]));
        }
        if let Some(xs) = v.as_strs_ref() {
            if idx < 0 || idx as usize >= xs.len() { return Err(AilError::new("E_INDEX", format!("index {n} out of range (len {})", xs.len())).with_node(node)); }
            return Ok(Value::str(xs.get_str(idx as usize)));
        }
        if let Some(xs) = v.as_floats_ref() {
            if idx < 0 || idx as usize >= xs.len() { return Err(AilError::new("E_INDEX", format!("index {n} out of range (len {})", xs.len())).with_node(node)); }
            return Ok(Value::Num(xs[idx as usize]));
        }
        if let Some(r) = v.as_recs_ref() {
            let nrows = r.nrows() as isize;
            if idx < 0 || idx >= nrows { return Err(AilError::new("E_INDEX", format!("index {n} out of range (len {})", nrows)).with_node(node)); }
            let i = idx as usize; let nc = r.ncols;
            return Ok(Value::recs_row_value(&r.keys, &r.flat[i * nc..i * nc + nc]));
        }
        if let Some(bs) = v.as_bytes_ref() {
            let nrows = bs.len() as isize;
            if idx < 0 || idx >= nrows { return Err(AilError::new("E_INDEX", format!("index {n} out of range (len {})", nrows)).with_node(node)); }
            return Ok(Value::Int(bs[idx as usize] as i64));
        }
        if let Some(mx) = v.as_matrix_ref() {
            let nrows = mx.nrows() as isize;
            if idx < 0 || idx >= nrows { return Err(AilError::new("E_INDEX", format!("index {n} out of range (len {})", nrows)).with_node(node)); }
            return Ok(mx.row_value(idx as usize));
        }
        Err(AilError::new("E_INDEX", format!("cannot index {}", v.type_name())).with_node(node))
    }
    pub fn index_str(v: Value, k: &str, node: &str) -> Result<Value, AilError> {
        if let Some(m) = v.as_map_ref() {
            return m.get(k).cloned().ok_or_else(|| AilError::new("E_INDEX", format!("key not found: {k}")).with_node(node));
        }
        Err(AilError::new("E_INDEX", format!("cannot index {}", v.type_name())).with_node(node))
    }

    use super::*;

    /// AOT: build a recursive lambda node as a VM lambda (shares Proto/TCO/depth guard with the interpreter).
    pub fn make_rec_lambda(params: Vec<String>, ptypes: Vec<Option<crate::ast::TypeExpr>>, body: crate::ast::Expr, globals: Vec<(String, Value)>, self_name: Option<String>) -> Value {
        let g: Arc<BTreeMap<String, Value>> = Arc::new(globals.into_iter().collect());
        let proto = compile_lambda(&params, &[], &body, &g, self_name.as_deref(), &[]).map(Arc::new);
        Value::Lambda(Arc::new(crate::value::Lambda { params, ptypes, body, globals: g, locals: Vec::new(), proto, self_name, group: None }))
    }

    /// AOT: build a mutually recursive lambda group as VM lambdas sharing one group cell.
    pub fn make_lambda_group(members: Vec<(String, Vec<String>, Vec<Option<crate::ast::TypeExpr>>, crate::ast::Expr)>, globals: Vec<(String, Value)>) -> Result<Vec<(String, Value)>, AilError> {
        let g: Arc<BTreeMap<String, Value>> = Arc::new(globals.into_iter().collect());
        let nodes: Vec<Node> = members.into_iter().map(|(name, params, ptypes, body)| Node { name, contract: None, expr: Expr::Lambda { params, ptypes, body: Box::new(body) }, line: 0 }).collect();
        let empty: HashMap<String, Value> = HashMap::new();
        eval_lambda_group(&nodes, &g, &empty)
    }

    pub fn binary(op: &str, a: Value, b: Value, node: &str) -> Result<Value, AilError> { eval_binary(op, a, b, node) }
    pub fn int_or_num_pub(i: i128) -> Value { int_or_num(i) }

    pub fn add(a: Value, b: Value, node: &str) -> Result<Value, AilError> {
        if let (Some(x), Some(y)) = (a.as_int(), b.as_int()) { return Ok(int_or_num(x as i128 + y as i128)); }
        if let (Some(x), Some(y)) = (a.as_num(), b.as_num()) { return Ok(Value::Num(x + y)); }
        eval_binary("+", a, b, node)
    }
    pub fn sub(a: Value, b: Value, node: &str) -> Result<Value, AilError> {
        if let (Some(x), Some(y)) = (a.as_int(), b.as_int()) {
            return Ok(x.checked_sub(y).map(Value::Int).unwrap_or(Value::Num(x as f64 - y as f64)));
        }
        if let (Some(x), Some(y)) = (a.as_num(), b.as_num()) { return Ok(Value::Num(x - y)); }
        eval_binary("-", a, b, node)
    }
    pub fn mul(a: Value, b: Value, node: &str) -> Result<Value, AilError> {
        if let (Some(x), Some(y)) = (a.as_int(), b.as_int()) {
            return Ok(x.checked_mul(y).map(Value::Int).unwrap_or(Value::Num(x as f64 * y as f64)));
        }
        if let (Some(x), Some(y)) = (a.as_num(), b.as_num()) { return Ok(Value::Num(x * y)); }
        eval_binary("*", a, b, node)
    }
    pub fn div(a: Value, b: Value, node: &str) -> Result<Value, AilError> { eval_binary("/", a, b, node) }
    pub fn rem(a: Value, b: Value, node: &str) -> Result<Value, AilError> { eval_binary("%", a, b, node) }
    pub fn eq(a: Value, b: Value, _node: &str) -> Result<Value, AilError> { Ok(Value::Bool(values_equal(&a, &b))) }
    pub fn ne(a: Value, b: Value, _node: &str) -> Result<Value, AilError> { Ok(Value::Bool(!values_equal(&a, &b))) }
    pub fn lt(a: Value, b: Value, node: &str) -> Result<Value, AilError> { eval_binary("<", a, b, node) }
    pub fn le(a: Value, b: Value, node: &str) -> Result<Value, AilError> { eval_binary("<=", a, b, node) }
    pub fn gt(a: Value, b: Value, node: &str) -> Result<Value, AilError> { eval_binary(">", a, b, node) }
    pub fn ge(a: Value, b: Value, node: &str) -> Result<Value, AilError> { eval_binary(">=", a, b, node) }
    pub fn unary(op: &str, v: Value, node: &str) -> Result<Value, AilError> { unary_value(op, v, node) }
    pub fn index(a: Value, b: Value, node: &str) -> Result<Value, AilError> { index_value(a, b, node) }

    pub fn apply_holes(f: &Value, args: &[Value], node: &str, holes: &HashMap<String, Value>) -> Result<Value, AilError> {
        if let Some(nf) = f.as_native() { return native_call(&nf, args, node); }
        if let Some(l) = f.as_lambda() { return call_lambda(&l, args, node, holes); }
        if let Some(name) = f.as_builtin() { return call_builtin(name.as_str(), args.to_vec(), node, holes); }
        Err(AilError::new("E_TYPE", format!("expected a function, got {}", f.type_name())).with_node(node))
    }

    pub fn apply(f: &Value, args: &[Value], node: &str) -> Result<Value, AilError> {
        {
    let __v = f;
    '__m: {
        if let Some(nf) = __v.as_native() { break '__m native_call(&nf, args, node); }
        if let Some(l) = __v.as_lambda() { break '__m call_lambda(&l, args, node, &HashMap::new()); }
        if let Some(name) = __v.as_builtin() { break '__m call_builtin(name.as_str(), args.to_vec(), node, &HashMap::new()); }
        { let other = __v; break '__m Err(AilError::new("E_RUNTIME", format!("{} is not callable", other.display())).with_node(node)); }
    }
}
    }

    pub fn call(f: Value, args: Vec<Value>, node: &str) -> Result<Value, AilError> {
        {
    let __v = f;
    '__m: {
        if let Some(nf) = __v.as_native() { break '__m native_call(&nf, &args, node); }
        if let Some(l) = __v.as_lambda() { break '__m call_lambda(&l, &args, node, &HashMap::new()); }
        if let Some(name) = __v.as_builtin() { break '__m call_builtin(&name, args, node, &HashMap::new()); }
        { let other = __v; break '__m Err(AilError::new("E_RUNTIME", format!("{} is not callable", other.display())).with_node(node)); }
    }
}
    }

    pub fn builtin(name: &str, args: Vec<Value>, node: &str) -> Result<Value, AilError> {
        call_builtin(name, args, node, &HashMap::new())
    }

    pub fn match_pattern(p: &Pattern, v: &Value) -> Option<BTreeMap<String, Value>> { try_match(p, v) }
    /// Allocation-free literal pattern tests used by AOT `when` fast paths (same semantics
    /// as the corresponding arms of `try_match`).
    #[inline]
    pub fn pat_nil(v: &Value) -> bool { v.is_nil() }
    #[inline]
    pub fn pat_bool(v: &Value, b: bool) -> bool { v.as_bool() == Some(b) }
    #[inline]
    pub fn pat_num(v: &Value, n: f64) -> bool {
        if let Some(i) = v.as_int() { (i as f64) == n } else if let Some(x) = v.as_num() { x == n } else { false }
    }
    #[inline]
    pub fn pat_str(v: &Value, s: &str) -> bool { v.as_str_ref().map(|x| x == s).unwrap_or(false) }

    pub fn no_match(v: &Value) -> AilError {
        AilError::new("E_MATCH", format!("no pattern arm matched value {}", v.display()))
    }

    pub fn check_contract(v: &Value, c: &TypeExpr, node: &str) -> Result<(), AilError> {
        if c.matches(v) { Ok(()) }
        else {
            Err(AilError::new("E_CONTRACT", format!("node `{node}` violates contract {} (got {})", c.show(), v.display())).with_node(node))
        }
    }

    pub fn hole(node: &str, contract: &TypeExpr, holes: &HashMap<String, Value>) -> Result<Value, AilError> {
        match holes.get(node) {
            Some(v) => {
                if contract.matches(v) { Ok(v.clone()) }
                else { Err(AilError::new("E_CONTRACT", format!("hole for `{node}` violates {} (got {})", contract.show(), v.display())).with_node(node)) }
            }
            None => Err(AilError::new("E_HOLE", format!("unresolved hole in node `{node}` (contract {})", contract.show())).with_node(node)),
        }
    }
    pub fn hole_annot(node: &str, contract: &TypeExpr, hint: Option<&str>, holes: &HashMap<String, Value>) -> Result<Value, AilError> {
        match holes.get(node) {
            Some(v) => {
                if contract.matches(v) { Ok(v.clone()) }
                else {
                    let h = hint.map(|h| format!("; hint: {h}")).unwrap_or_default();
                    Err(AilError::new("E_CONTRACT", format!("hole for `{node}` violates {} (got {}){h}", contract.show(), v.display())).with_node(node))
                }
            }
            None => {
                let h = hint.map(|h| format!("; hint: {h}")).unwrap_or_default();
                Err(AilError::new("E_HOLE", format!("unresolved hole in node `{node}` (contract {}){h}", contract.show())).with_node(node))
            }
        }
    }
}

#[cfg(test)]
mod arity_tests {
    #[test]
    fn every_builtin_has_a_static_arity() {
        let missing: Vec<&str> = super::BUILTINS.iter().copied().filter(|n| super::builtin_arity(n).is_none()).collect();
        assert!(missing.is_empty(), "builtins missing from builtin_arity(): {missing:?}");
        // spot checks: variadic + optional-arg forms
        assert_eq!(super::builtin_arity("print"), Some((0, usize::MAX)));
        assert_eq!(super::builtin_arity("merge"), Some((2, usize::MAX)));
        assert_eq!(super::builtin_arity("len"), Some((1, 1)));
        assert_eq!(super::builtin_arity("http_get"), Some((1, 2)));
        assert_eq!(super::builtin_arity("fold_while"), Some((3, 4)));
        assert_eq!(super::builtin_arity("not_a_builtin"), None);
    }
}
