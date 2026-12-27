//! Error-code registry shared by the interpreter and the embedded AOT runtime.
//!
//! Single source of truth for every `E_*` code: exit status, category, and a short summary.
//! `ail2 errors` prints this table (`--json` for machine-readable output).

#[derive(Clone, Copy, Debug)]
pub struct ErrorInfo {
    pub code: &'static str,
    pub exit_code: i32,
    pub category: &'static str,
    pub summary: &'static str,
}

pub const ALL: &[ErrorInfo] = &[
    ErrorInfo { code: "E_AMQP", exit_code: 13, category: "protocol", summary: "AMQP protocol error" },
    ErrorInfo { code: "E_AOT", exit_code: 13, category: "toolchain", summary: "AOT build or code generation error" },
    ErrorInfo { code: "E_ARGS", exit_code: 13, category: "core", summary: "Invalid arguments, option value, or filter" },
    ErrorInfo { code: "E_ARITY", exit_code: 13, category: "core", summary: "Wrong number of arguments to a function or builtin" },
    ErrorInfo { code: "E_AUDIO", exit_code: 13, category: "media", summary: "Audio decode, encode, or format error" },
    ErrorInfo { code: "E_AUTODIFF", exit_code: 13, category: "math", summary: "Automatic differentiation error" },
    ErrorInfo { code: "E_BROWSER", exit_code: 13, category: "system", summary: "Headless browser launch or DOM/render error" },
    ErrorInfo { code: "E_CANCELLED", exit_code: 13, category: "core", summary: "Operation or task was cancelled" },
    ErrorInfo { code: "E_CHANNEL", exit_code: 13, category: "core", summary: "Channel send/receive error" },
    ErrorInfo { code: "E_CONTRACT", exit_code: 10, category: "core", summary: "Value violates a declared contract" },
    ErrorInfo { code: "E_CRYPTO", exit_code: 13, category: "crypto", summary: "Cryptographic operation or key error" },
    ErrorInfo { code: "E_CSV", exit_code: 13, category: "data", summary: "CSV parse or write error" },
    ErrorInfo { code: "E_CYCLE", exit_code: 13, category: "core", summary: "Dependency cycle in the plan graph" },
    ErrorInfo { code: "E_DATAFRAME", exit_code: 13, category: "math", summary: "Dataframe shape/type/column error" },
    ErrorInfo { code: "E_DATE", exit_code: 13, category: "data", summary: "Date/time parse or formatting error" },
    ErrorInfo { code: "E_DB", exit_code: 13, category: "data", summary: "Database query or transaction error" },
    ErrorInfo { code: "E_DEBUG", exit_code: 5, category: "core", summary: "Debugger stopped on a breakpoint or step" },
    ErrorInfo { code: "E_DEPTH", exit_code: 13, category: "core", summary: "Call depth limit exceeded" },
    ErrorInfo { code: "E_EFFECT", exit_code: 15, category: "core", summary: "Conflicting or disallowed side effects" },
    ErrorInfo { code: "E_ENCODING", exit_code: 13, category: "data", summary: "Character encoding or byte conversion error" },
    ErrorInfo { code: "E_FFI", exit_code: 13, category: "ffi", summary: "Foreign function interface error" },
    ErrorInfo { code: "E_FMT", exit_code: 13, category: "toolchain", summary: "Source formatting check or write error" },
    ErrorInfo { code: "E_FTP", exit_code: 13, category: "protocol", summary: "FTP protocol error" },
    ErrorInfo { code: "E_GRPC", exit_code: 13, category: "protocol", summary: "gRPC protocol error" },
    ErrorInfo { code: "E_GUI", exit_code: 13, category: "ui", summary: "Native GUI backend or widget error" },
    ErrorInfo { code: "E_HOLE", exit_code: 13, category: "core", summary: "Unresolved or invalid hole value" },
    ErrorInfo { code: "E_HTML", exit_code: 13, category: "data", summary: "HTML parse, select, or serialization error" },
    ErrorInfo { code: "E_HTTP", exit_code: 13, category: "net", summary: "HTTP client/server request error" },
    ErrorInfo { code: "E_IMAGE", exit_code: 13, category: "media", summary: "Image decode, encode, or pixel error" },
    ErrorInfo { code: "E_IMAP", exit_code: 13, category: "protocol", summary: "IMAP protocol error" },
    ErrorInfo { code: "E_IMPORT", exit_code: 13, category: "toolchain", summary: "Module import resolution error" },
    ErrorInfo { code: "E_INDEX", exit_code: 13, category: "core", summary: "List, string, or map index out of range or wrong kind" },
    ErrorInfo { code: "E_INI", exit_code: 13, category: "data", summary: "INI parse or write error" },
    ErrorInfo { code: "E_IO", exit_code: 13, category: "io", summary: "File or stream I/O error" },
    ErrorInfo { code: "E_KAFKA", exit_code: 13, category: "protocol", summary: "Kafka protocol error" },
    ErrorInfo { code: "E_LINALG", exit_code: 13, category: "math", summary: "Linear algebra computation error" },
    ErrorInfo { code: "E_MATCH", exit_code: 13, category: "core", summary: "No when pattern arm matched the value" },
    ErrorInfo { code: "E_MATH", exit_code: 13, category: "math", summary: "Math domain, overflow, or numeric error" },
    ErrorInfo { code: "E_ML", exit_code: 13, category: "math", summary: "Machine learning model/tensor error" },
    ErrorInfo { code: "E_MONGO", exit_code: 13, category: "protocol", summary: "MongoDB protocol error" },
    ErrorInfo { code: "E_MQTT", exit_code: 13, category: "protocol", summary: "MQTT protocol error" },
    ErrorInfo { code: "E_MYSQL", exit_code: 13, category: "protocol", summary: "MySQL protocol error" },
    ErrorInfo { code: "E_NET", exit_code: 13, category: "net", summary: "Network socket, DNS, or TLS transport error" },
    ErrorInfo { code: "E_NOTIMPL", exit_code: 13, category: "toolchain", summary: "Feature is not implemented on this platform" },
    ErrorInfo { code: "E_OS", exit_code: 13, category: "system", summary: "Operating system command or signal error" },
    ErrorInfo { code: "E_PARSE", exit_code: 13, category: "core", summary: "Source parse or syntax error" },
    ErrorInfo { code: "E_POP3", exit_code: 13, category: "protocol", summary: "POP3 protocol error" },
    ErrorInfo { code: "E_POSTGRES", exit_code: 13, category: "protocol", summary: "PostgreSQL protocol error" },
    ErrorInfo { code: "E_PROTOBUF", exit_code: 13, category: "protocol", summary: "Protobuf encode/decode error" },
    ErrorInfo { code: "E_REDIS", exit_code: 13, category: "protocol", summary: "Redis protocol error" },
    ErrorInfo { code: "E_REGEX", exit_code: 13, category: "data", summary: "Regular expression compile or match error" },
    ErrorInfo { code: "E_RUNTIME", exit_code: 13, category: "core", summary: "Generic runtime or evaluation error" },
    ErrorInfo { code: "E_SANDBOX", exit_code: 13, category: "sandbox", summary: "Sandbox policy or OS isolation error" },
    ErrorInfo { code: "E_SFTP", exit_code: 13, category: "protocol", summary: "SFTP protocol error" },
    ErrorInfo { code: "E_SMTP", exit_code: 13, category: "protocol", summary: "SMTP protocol error" },
    ErrorInfo { code: "E_SSH", exit_code: 13, category: "protocol", summary: "SSH protocol error" },
    ErrorInfo { code: "E_STATIC", exit_code: 15, category: "core", summary: "Static check error (unbound, duplicate, contract mismatch)" },
    ErrorInfo { code: "E_STATS", exit_code: 13, category: "math", summary: "Statistics computation error" },
    ErrorInfo { code: "E_TAR", exit_code: 13, category: "data", summary: "TAR archive read or write error" },
    ErrorInfo { code: "E_TLS", exit_code: 13, category: "crypto", summary: "TLS/HTTPS certificate or handshake error" },
    ErrorInfo { code: "E_TOML", exit_code: 13, category: "data", summary: "TOML parse or write error" },
    ErrorInfo { code: "E_TYPE", exit_code: 13, category: "core", summary: "Value has the wrong type" },
    ErrorInfo { code: "E_UNBOUND", exit_code: 13, category: "core", summary: "Reference to an unbound name" },
    ErrorInfo { code: "E_USER", exit_code: 13, category: "core", summary: "User-defined failure from fail()" },
    ErrorInfo { code: "E_VERIFY", exit_code: 10, category: "core", summary: "verify() assertion failed" },
    ErrorInfo { code: "E_VIDEO", exit_code: 13, category: "media", summary: "Video probe, decode, or encode error" },
    ErrorInfo { code: "E_WS", exit_code: 13, category: "net", summary: "WebSocket protocol or connection error" },
    ErrorInfo { code: "E_XML", exit_code: 13, category: "data", summary: "XML parse or query error" },
    ErrorInfo { code: "E_YAML", exit_code: 13, category: "data", summary: "YAML parse or write error" },
    ErrorInfo { code: "E_ZIP", exit_code: 13, category: "data", summary: "ZIP archive read or write error" },
    ErrorInfo { code: "E_ZLIB", exit_code: 13, category: "data", summary: "zlib/gzip compression or decompression error" },
];

pub fn lookup(code: &str) -> Option<&'static ErrorInfo> {
    ALL.iter().find(|e| e.code == code)
}

pub fn exit_code(code: &str) -> i32 {
    lookup(code).map(|e| e.exit_code).unwrap_or(13)
}
