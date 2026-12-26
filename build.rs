use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=vendor/sqlite3.c");
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let target = env::var("TARGET").unwrap();
    let env_key = |prefix: &str| -> Option<String> {
        env::var(format!("{prefix}_{}", target.replace('-', "_"))).ok()
            .or_else(|| env::var(format!("{prefix}_{}", target.replace('-', "_").to_uppercase())).ok())
            .or_else(|| env::var(prefix).ok())
    };
    let (cc, ar, is_msvc) = if target.contains("msvc") {
        (env_key("CC").unwrap_or_else(|| "cl".to_string()), env_key("AR").unwrap_or_else(|| "lib".to_string()), true)
    } else if target.contains("windows") {
        (env_key("CC").unwrap_or_else(|| "x86_64-w64-mingw32-gcc".to_string()),
         env_key("AR").unwrap_or_else(|| "x86_64-w64-mingw32-ar".to_string()), false)
    } else {
        (env_key("CC").unwrap_or_else(|| "cc".to_string()), env_key("AR").unwrap_or_else(|| "ar".to_string()), false)
    };
    let obj = out_dir.join("sqlite3.o");
    let lib = out_dir.join("libsqlite3.a");
    let mut cmd = Command::new(&cc);
    if is_msvc {
        cmd.args(["/nologo", "/O2", "/DSQLITE_THREADSAFE=1", "/DSQLITE_OMIT_LOAD_EXTENSION", "/DSQLITE_DEFAULT_FOREIGN_KEYS=1", "/c", "vendor/sqlite3.c", &format!("/Fo{}", obj.display())]);
    } else {
        cmd.args(["-O2", "-DSQLITE_THREADSAFE=1", "-DSQLITE_OMIT_LOAD_EXTENSION", "-DSQLITE_DEFAULT_FOREIGN_KEYS=1", "-c", "vendor/sqlite3.c", "-o"])
            .arg(&obj);
    }
    let status = cmd.status().unwrap_or_else(|e| panic!("failed to run C compiler {cc}: {e}"));
    if !status.success() { panic!("sqlite3.c compilation failed with {cc}"); }
    let status = if is_msvc {
        Command::new(&ar).arg(format!("/OUT:{}", lib.display())).arg(&obj).status()
    } else {
        Command::new(&ar).args(["rcs"]).arg(&lib).arg(&obj).status()
    }.unwrap_or_else(|e| panic!("failed to run archiver {ar}: {e}"));
    if !status.success() { panic!("sqlite3 archive creation failed with {ar}"); }
    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=dylib=m");
    if target.contains("windows") {
        println!("cargo:rustc-link-lib=dylib=ws2_32");
    }
}
