use std::env;
fn main() {
    let a: Vec<String> = env::args().collect();
    let mode = a[1].as_str(); let n: i64 = a[2].parse().unwrap();
    match mode {
        "sum" => { let mut s: i64 = 0; for i in 0..n { s = s.wrapping_add(i); } if s != 499999500000 { std::process::exit(1); } println!("{}", s); }
        "sq" => { let mut s: i64 = 0; for i in 0..n { s = s.wrapping_add(i.wrapping_mul(i)); } if s != 333332833333500000 { std::process::exit(1); } println!("{}", s); }
        "list_sq" => { let mut v: Vec<i64> = Vec::with_capacity(n as usize); for i in 0..n { v.push(i); } let mut s: i64 = 0; for x in &v { s = s.wrapping_add(x.wrapping_mul(*x)); } if s != 333332833333500000 { std::process::exit(1); } println!("{}", s); }
        "chain" => { let mut out: Vec<i64> = Vec::new(); for i in 0..n { if i % 3 == 0 { out.push(i * 2 + 1); } } if out.len() != 66667 { std::process::exit(1); } println!("{}", out.len()); }
        _ => {}
    }
}
