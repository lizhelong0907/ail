use std::collections::BTreeMap;
use std::sync::Arc;

use crate::ast::{Expr, Pattern, TypeExpr};
use crate::eval::AilError;

#[derive(Debug, Clone)]
pub enum Op {
    Const(u32),
    Param(u32),
    Captured(u32),
    Slot(u32),
    SelfRef,
    Rec(u32), // index into Lambda.group (mutually recursive lambda group)
    Global(u32),
    Builtin(u32),
    List(u32),
    Map(u32),
    Index,
    Unary(&'static str),
    Binary(&'static str),
    JumpIfFalse(u32),
    JumpIfTrue(u32),
    Jump(u32),
    Pop,
    Call(u32),
    CallBuiltin(u32, u32),
    TailSelf(u32),      // tail call to this lambda: reuse the frame (args count)
    TailRec(u32, u32),  // tail call to group member index: reuse the frame
    Hole(TypeExpr),
    WhenEnter,
    WhenEnd(u32),
    WhenNoMatch,
    Pattern(u32, u32, u32), // pattern idx, fail target, binding count
    PopSlots(u32),
}

#[derive(Clone)]
pub struct Proto {
    pub ops: Vec<Op>,
    pub consts: Vec<Value>,
    pub names: Vec<String>,
    pub patterns: Vec<Pattern>,
}

#[derive(Clone)]
pub struct Lambda {
    pub params: Vec<String>,
    /// Optional per-parameter type annotations (`(x: number) => ...`); checked on every call.
    pub ptypes: Vec<Option<crate::ast::TypeExpr>>,
    pub body: Expr,
    pub globals: Arc<BTreeMap<String, Value>>,
    pub locals: Vec<(String, Value)>,
    pub proto: Option<Arc<Proto>>,
    pub self_name: Option<String>,
    /// Mutually recursive lambda group: shared cell holding every member (indexed by Op::Rec).
    pub group: Option<Arc<std::sync::OnceLock<Vec<(String, Arc<Lambda>)>>>>,
}

#[derive(Clone)]
pub struct NativeFn(pub Arc<dyn Fn(&[Value]) -> Result<Value, AilError> + Send + Sync>, pub Option<Arc<str>>, pub Option<usize>);
impl NativeFn {
    pub fn call(&self, args: &[Value]) -> Result<Value, AilError> { (self.0)(args) }
    pub fn frame_name(&self) -> Option<&str> { self.1.as_deref() }
    pub fn arity(&self) -> Option<usize> { self.2 }
}

pub const SMALL_LIST_CAP: usize = 4;
pub enum ListData {
    Small { len: u8, items: [Value; SMALL_LIST_CAP] },
    Big(Vec<Value>),
}
impl ListData {
    fn from_vec(xs: Vec<Value>) -> ListData {
        let len = xs.len();
        if len <= SMALL_LIST_CAP {
            let mut items: [Value; SMALL_LIST_CAP] = std::array::from_fn(|_| Value::Nil);
            for (i, v) in xs.into_iter().enumerate() { items[i] = v; }
            ListData::Small { len: len as u8, items }
        } else {
            ListData::Big(xs)
        }
    }
    #[inline(always)]
    pub fn as_slice(&self) -> &[Value] {
        match self {
            ListData::Small { len, items } => &items[..*len as usize],
            ListData::Big(xs) => xs.as_slice(),
        }
    }
    pub fn to_vec(&self) -> Vec<Value> { self.as_slice().to_vec() }
    pub fn len(&self) -> usize { self.as_slice().len() }
    pub fn is_empty(&self) -> bool { self.len() == 0 }
}
impl std::ops::Deref for ListData {
    type Target = [Value];
    #[inline(always)]
    fn deref(&self) -> &[Value] { self.as_slice() }
}

pub enum MapData {
    Small1([(Arc<String>, Value); 1]),
    Small2([(Arc<String>, Value); 2]),
    Small3([(Arc<String>, Value); 3]),
    Small4([(Arc<String>, Value); 4]),
    Big(Vec<(Arc<String>, Value)>),
}
impl MapData {
    #[inline(always)]
    pub fn entries(&self) -> &[(Arc<String>, Value)] {
        match self {
            MapData::Small1(a) => a,
            MapData::Small2(a) => a,
            MapData::Small3(a) => a,
            MapData::Small4(a) => a,
            MapData::Big(v) => v.as_slice(),
        }
    }
    pub fn len(&self) -> usize { self.entries().len() }
    pub fn is_empty(&self) -> bool { self.entries().is_empty() }
    #[inline]
    pub fn get(&self, k: &str) -> Option<&Value> {
        match self {
            MapData::Small1(a) => if a[0].0.as_str() == k { Some(&a[0].1) } else { None },
            MapData::Small2(a) => {
                if a[0].0.as_str() == k { Some(&a[0].1) }
                else if a[1].0.as_str() == k { Some(&a[1].1) }
                else { None }
            }
            MapData::Small3(a) => {
                if a[0].0.as_str() == k { Some(&a[0].1) }
                else if a[1].0.as_str() == k { Some(&a[1].1) }
                else if a[2].0.as_str() == k { Some(&a[2].1) }
                else { None }
            }
            MapData::Small4(a) => {
                if a[0].0.as_str() == k { Some(&a[0].1) }
                else if a[1].0.as_str() == k { Some(&a[1].1) }
                else if a[2].0.as_str() == k { Some(&a[2].1) }
                else if a[3].0.as_str() == k { Some(&a[3].1) }
                else { None }
            }
            MapData::Big(v) => {
                v.binary_search_by(|(key, _)| key.as_str().cmp(k)).ok().map(|i| &v[i].1)
            }
        }
    }
    #[inline(always)]
    pub fn contains_key(&self, k: &str) -> bool { self.get(k).is_some() }
    pub fn iter(&self) -> std::slice::Iter<'_, (Arc<String>, Value)> { self.entries().iter() }
    pub fn to_btreemap(&self) -> BTreeMap<String, Value> {
        self.entries().iter().map(|(k, v)| (k.as_str().to_string(), v.clone())).collect()
    }
    /// Copy-on-write single-key update (keys are `Arc<String>`, values are `Arc`-shared): O(n) pointer
    /// copies instead of re-allocating every key string.
    pub fn put_entry(&self, k: Arc<String>, v: Value) -> MapData {
        let mut ents: Vec<(Arc<String>, Value)> = self.entries().to_vec();
        match ents.binary_search_by(|(ek, _)| ek.as_str().cmp(k.as_str())) {
            Ok(i) => { ents[i].1 = v; }
            Err(i) => { ents.insert(i, (k, v)); }
        }
        MapData::from_sorted(ents)
    }
    fn from_sorted(entries: Vec<(Arc<String>, Value)>) -> MapData {
        match entries.len() {
            0 => MapData::Big(Vec::new()),
            1 => MapData::Small1([entries.into_iter().next().unwrap()]),
            2 => { let mut it = entries.into_iter(); MapData::Small2([it.next().unwrap(), it.next().unwrap()]) }
            3 => { let mut it = entries.into_iter(); MapData::Small3([it.next().unwrap(), it.next().unwrap(), it.next().unwrap()]) }
            4 => { let mut it = entries.into_iter(); MapData::Small4([it.next().unwrap(), it.next().unwrap(), it.next().unwrap(), it.next().unwrap()]) }
            _ => MapData::Big(entries),
        }
    }
    fn from_unsorted(mut entries: Vec<(Arc<String>, Value)>) -> MapData {
        entries.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        let mut out: Vec<(Arc<String>, Value)> = Vec::with_capacity(entries.len());
        for e in entries {
            if let Some(last) = out.last_mut() {
                if last.0.as_str() == e.0.as_str() { *last = e; continue; }
            }
            out.push(e);
        }
        MapData::from_sorted(out)
    }
}
impl std::ops::Index<&str> for MapData {
    type Output = Value;
    fn index(&self, k: &str) -> &Value {
        self.get(k).expect("key not found")
    }
}

pub struct MatrixData {
    pub width: usize,
    pub flat: Vec<Value>,
    pub bytes: Option<Vec<u8>>,
    pub buf: Option<Arc<std::sync::Mutex<Vec<u8>>>>,
}
impl MatrixData {
    pub fn nrows(&self) -> usize { if self.width == 0 { 0 } else { self.flat.len() / self.width } }
}
impl MatrixData {
    pub fn row_value(&self, i: usize) -> Value {
        let w = self.width;
        let s = i * w;
        match w {
            1 => Value::list1(self.flat[s].clone()),
            2 => Value::list2(self.flat[s].clone(), self.flat[s + 1].clone()),
            3 => Value::list3(self.flat[s].clone(), self.flat[s + 1].clone(), self.flat[s + 2].clone()),
            4 => Value::list4(self.flat[s].clone(), self.flat[s + 1].clone(), self.flat[s + 2].clone(), self.flat[s + 3].clone()),
            _ => Value::list(self.flat[s..s + w].to_vec()),
        }
    }
}

pub struct StrsData {
    pub data: String,
    pub offsets: Vec<usize>,
}

impl StrsData {
    #[inline]
    pub fn len(&self) -> usize { self.offsets.len().saturating_sub(1) }
    #[inline]
    pub fn get_str(&self, i: usize) -> &str {
        let s = self.offsets[i];
        let e = self.offsets[i + 1];
        &self.data[s..e]
    }
    #[inline]
    pub fn get_string(&self, i: usize) -> String { self.get_str(i).to_string() }
    #[inline]
    pub fn iter(&self) -> StrsIter<'_> { StrsIter { data: &self.data, offsets: &self.offsets, i: 0 } }
    pub fn to_arc_strings(&self) -> Vec<Arc<String>> {
        self.iter().map(|s| Arc::new(s.to_string())).collect()
    }
    pub fn to_strings(&self) -> Vec<String> {
        self.iter().map(|s| s.to_string()).collect()
    }
}

pub struct StrsIter<'a> {
    data: &'a str,
    offsets: &'a [usize],
    i: usize,
}

impl<'a> Iterator for StrsIter<'a> {
    type Item = &'a str;
    fn next(&mut self) -> Option<&'a str> {
        if self.i + 1 >= self.offsets.len() { return None; }
        let s = self.offsets[self.i];
        let e = self.offsets[self.i + 1];
        self.i += 1;
        Some(&self.data[s..e])
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.offsets.len().saturating_sub(1).saturating_sub(self.i);
        (n, Some(n))
    }
}

pub struct RecsData {
    pub keys: Arc<Vec<Arc<String>>>,
    pub ncols: usize,
    pub flat: Vec<Value>,
}
impl RecsData {
    pub fn nrows(&self) -> usize { if self.ncols == 0 { 0 } else { self.flat.len() / self.ncols } }
}

#[repr(transparent)]
pub struct Value(u64);

const _: () = assert!(std::mem::size_of::<Value>() == 8);

// 8-byte NaN-boxed value representation.
// - Any bit pattern with top 16 bits < 0xFFF1 is an IEEE f64 (all non-NaN values,
//   including -inf at 0xFFF0; NaN is canonicalised to a positive quiet NaN).
// - Top 16 bits >= 0xFFF1 are tags; low 48 bits hold either a small signed i64
//   or a 48-bit user-space pointer to the Arc data allocation.
const PAYLOAD_MASK: u64 = (1u64 << 48) - 1;
const CANON_NAN: u64 = 0x7FF8_0000_0000_0001;
const T_STR: u16 = 0xFFF1;
const T_LIST: u16 = 0xFFF2;
const T_INTS: u16 = 0xFFF3;
const T_STRS: u16 = 0xFFF4;
const T_MAP: u16 = 0xFFF5;
const T_LAMBDA: u16 = 0xFFF6;
const T_NATIVE: u16 = 0xFFF7;
const T_BUILTIN: u16 = 0xFFF8;
const T_INT48: u16 = 0xFFF9;
const T_BIGINT: u16 = 0xFFFA;
const T_NIL: u16 = 0xFFFB;
const T_FALSE: u16 = 0xFFFC;
const T_TRUE: u16 = 0xFFFD;
const T_FLOATS: u16 = 0xFFFE;
const T_RECS: u16 = 0xFFFF;
// 0xFFF0 normally encodes -inf (payload 0); nonzero payloads are matrix tags.
const T_MATRIX: u16 = 0xFFF0;

#[inline(always)]
fn tag_of(bits: u64) -> u16 { (bits >> 48) as u16 }

#[inline(always)]
fn is_ptr_bits(bits: u64) -> bool {
    let t = tag_of(bits);
    (T_STR..=T_BIGINT).contains(&t) || t == T_FLOATS || t == T_RECS || (t == T_MATRIX && (bits & PAYLOAD_MASK) != 0)
}

#[inline(always)]
fn from_arc<T>(tag: u16, arc: Arc<T>) -> Value {
    let p = Arc::into_raw(arc) as u64;
    debug_assert!(p & !PAYLOAD_MASK == 0, "value heap pointer exceeds 48-bit payload");
    Value(((tag as u64) << 48) | (p & PAYLOAD_MASK))
}

#[inline(always)]
fn arc_raw<'a, T>(bits: u64) -> &'a T {
    let p = (bits & PAYLOAD_MASK) as usize as *const T;
    unsafe { &*p }
}

#[inline(always)]
fn clone_arc<T>(bits: u64) -> Arc<T> {
    let p = (bits & PAYLOAD_MASK) as usize as *const T;
    unsafe { Arc::increment_strong_count(p); Arc::from_raw(p) }
}

#[inline(always)]
fn inc_arc<T>(bits: u64) {
    let p = (bits & PAYLOAD_MASK) as usize as *const T;
    unsafe { Arc::increment_strong_count(p) }
}

#[inline(always)]
fn dec_arc<T>(bits: u64) {
    let p = (bits & PAYLOAD_MASK) as usize as *const T;
    unsafe { drop(Arc::from_raw(p)) }
}

impl Clone for Value {
    #[inline(always)]
    fn clone(&self) -> Self {
        let bits = self.0;
        let t = tag_of(bits);
        if is_ptr_bits(bits) {
            match t {
                T_STR | T_BUILTIN => inc_arc::<String>(bits),
                T_LIST => inc_arc::<ListData>(bits),
                T_INTS => inc_arc::<Vec<i64>>(bits),
                T_STRS => inc_arc::<StrsData>(bits),
                T_MAP => inc_arc::<MapData>(bits),
                T_LAMBDA => inc_arc::<Lambda>(bits),
                T_NATIVE => inc_arc::<NativeFn>(bits),
                T_BIGINT => inc_arc::<i64>(bits),
                T_FLOATS => inc_arc::<Vec<f64>>(bits),
                T_RECS => inc_arc::<RecsData>(bits),
                T_MATRIX => inc_arc::<MatrixData>(bits),
                _ => {}
            }
        }
        Value(bits)
    }
}

impl Drop for Value {
    #[inline(always)]
    fn drop(&mut self) {
        let bits = self.0;
        let t = tag_of(bits);
        if is_ptr_bits(bits) {
            match t {
                T_STR | T_BUILTIN => dec_arc::<String>(bits),
                T_LIST => dec_arc::<ListData>(bits),
                T_INTS => dec_arc::<Vec<i64>>(bits),
                T_STRS => dec_arc::<StrsData>(bits),
                T_MAP => dec_arc::<MapData>(bits),
                T_LAMBDA => dec_arc::<Lambda>(bits),
                T_NATIVE => dec_arc::<NativeFn>(bits),
                T_BIGINT => dec_arc::<i64>(bits),
                T_FLOATS => dec_arc::<Vec<f64>>(bits),
                T_RECS => dec_arc::<RecsData>(bits),
                T_MATRIX => dec_arc::<MatrixData>(bits),
                _ => {}
            }
        }
    }
}

#[allow(non_snake_case)]
impl Value {
    pub const Nil: Value = Value(((T_NIL as u64) << 48));
    #[inline(always)]
    pub fn Bool(b: bool) -> Value { Value(((if b { T_TRUE } else { T_FALSE } as u64) << 48)) }
    #[inline(always)]
    pub fn Int(i: i64) -> Value {
        if i >= -(1i64 << 47) && i < (1i64 << 47) {
            Value(((T_INT48 as u64) << 48) | ((i as u64) & PAYLOAD_MASK))
        } else {
            from_arc(T_BIGINT, Arc::new(i))
        }
    }
    #[inline(always)]
    pub fn Num(n: f64) -> Value {
        if n.is_nan() { Value(CANON_NAN) } else { Value(n.to_bits()) }
    }
    pub fn Str(s: Arc<String>) -> Value { from_arc(T_STR, s) }
    pub fn List(xs: Arc<ListData>) -> Value { from_arc(T_LIST, xs) }
    pub fn Ints(xs: Arc<Vec<i64>>) -> Value { from_arc(T_INTS, xs) }
    pub fn Strs(xs: Arc<StrsData>) -> Value { from_arc(T_STRS, xs) }
    pub fn Floats(xs: Arc<Vec<f64>>) -> Value { from_arc(T_FLOATS, xs) }
    pub fn Recs(r: Arc<RecsData>) -> Value { from_arc(T_RECS, r) }
    pub fn Matrix(m: Arc<MatrixData>) -> Value { from_arc(T_MATRIX, m) }
    pub fn Map(m: Arc<MapData>) -> Value { from_arc(T_MAP, m) }
    pub fn Lambda(l: Arc<Lambda>) -> Value { from_arc(T_LAMBDA, l) }
    pub fn Native(n: Arc<NativeFn>) -> Value { from_arc(T_NATIVE, n) }
    pub fn Builtin(s: Arc<String>) -> Value { from_arc(T_BUILTIN, s) }

    pub fn str(s: impl IntoAilStr) -> Value { Value::Str(Arc::new(s.into_ail_str())) }
    pub fn builtin(name: impl Into<String>) -> Value { Value::Builtin(Arc::new(name.into())) }
    pub fn native<F>(f: F) -> Value where F: Fn(&[Value]) -> Result<Value, AilError> + Send + Sync + 'static {
        Value::Native(Arc::new(NativeFn(Arc::new(f), None, None)))
    }
    pub fn native_named<F>(f: F, name: &str) -> Value where F: Fn(&[Value]) -> Result<Value, AilError> + Send + Sync + 'static {
        Value::Native(Arc::new(NativeFn(Arc::new(f), Some(Arc::from(name)), None)))
    }
    pub fn native_lambda<F>(f: F, name: &str, arity: usize) -> Value where F: Fn(&[Value]) -> Result<Value, AilError> + Send + Sync + 'static {
        Value::Native(Arc::new(NativeFn(Arc::new(f), Some(Arc::from(name)), Some(arity))))
    }
    pub fn list(xs: Vec<Value>) -> Value { Value::List(Arc::new(ListData::from_vec(xs))) }
    pub fn small_list(len: usize, items: [Value; SMALL_LIST_CAP]) -> Value {
        Value::List(Arc::new(ListData::Small { len: len as u8, items }))
    }
    pub fn list1(a: Value) -> Value {
        let mut items: [Value; SMALL_LIST_CAP] = std::array::from_fn(|_| Value::Nil);
        items[0] = a;
        Value::small_list(1, items)
    }
    pub fn list2(a: Value, b: Value) -> Value {
        let mut items: [Value; SMALL_LIST_CAP] = std::array::from_fn(|_| Value::Nil);
        items[0] = a; items[1] = b;
        Value::small_list(2, items)
    }
    pub fn list3(a: Value, b: Value, c: Value) -> Value {
        let mut items: [Value; SMALL_LIST_CAP] = std::array::from_fn(|_| Value::Nil);
        items[0] = a; items[1] = b; items[2] = c;
        Value::small_list(3, items)
    }
    pub fn list4(a: Value, b: Value, c: Value, d: Value) -> Value {
        let mut items: [Value; SMALL_LIST_CAP] = std::array::from_fn(|_| Value::Nil);
        items[0] = a; items[1] = b; items[2] = c; items[3] = d;
        Value::small_list(4, items)
    }
    pub fn ints(xs: Vec<i64>) -> Value { Value::Ints(Arc::new(xs)) }
    pub fn strs(xs: Vec<Arc<String>>) -> Value {
        Value::strs_from_str_iter(xs.iter().map(|s| s.as_str()))
    }
    pub fn strs_from_strings(xs: Vec<String>) -> Value {
        Value::strs_from_str_iter(xs.iter().map(|s| s.as_str()))
    }
    pub fn strs_from_str_iter<'a, I: IntoIterator<Item = &'a str>>(xs: I) -> Value {
        let it = xs.into_iter();
        let (lo, _) = it.size_hint();
        let mut data = String::new();
        let mut offsets = Vec::with_capacity(lo + 1);
        offsets.push(0usize);
        for s in it {
            data.push_str(s);
            offsets.push(data.len());
        }
        Value::strs_from_raw(data, offsets)
    }
    pub fn strs_from_raw(data: String, offsets: Vec<usize>) -> Value {
        Value::Strs(Arc::new(StrsData { data, offsets }))
    }
    pub fn floats(xs: Vec<f64>) -> Value { Value::Floats(Arc::new(xs)) }
    pub fn recs(keys: Vec<Arc<String>>, flat: Vec<Value>) -> Value {
        let keys = Arc::new(keys);
        Value::recs_shared(keys, flat)
    }
    pub fn recs_shared(keys: Arc<Vec<Arc<String>>>, flat: Vec<Value>) -> Value {
        let ncols = keys.len();
        Value::Recs(Arc::new(RecsData { keys, ncols, flat }))
    }
    pub fn matrix(width: usize, flat: Vec<Value>) -> Value {
        Value::Matrix(Arc::new(MatrixData { width, flat, bytes: None, buf: None }))
    }
    pub fn bytes(data: Vec<u8>) -> Value {
        Value::Matrix(Arc::new(MatrixData { width: 0, flat: Vec::new(), bytes: Some(data), buf: None }))
    }
    /// Mutable byte buffer: a shared handle (Arc<Mutex<Vec<u8>>>). Mutation is visible through every
    /// clone of the value; snapshot with `buf_to_bytes` / `bytes` when an immutable copy is needed.
    pub fn buffer(data: Vec<u8>) -> Value {
        Value::Matrix(Arc::new(MatrixData { width: 0, flat: Vec::new(), bytes: None, buf: Some(Arc::new(std::sync::Mutex::new(data))) }))
    }
    pub fn recs_row_value(keys: &[Arc<String>], vals: &[Value]) -> Value {
        let entries: Vec<(Arc<String>, Value)> = keys.iter().cloned().zip(vals.iter().cloned()).collect();
        Value::map_sorted_entries(entries)
    }
    pub fn map_sorted_entries(entries: Vec<(Arc<String>, Value)>) -> Value {
        Value::Map(Arc::new(MapData::from_sorted(entries)))
    }
    pub fn map_sorted(entries: Vec<(Arc<String>, Value)>) -> Value { Value::Map(Arc::new(MapData::from_sorted(entries))) }
    pub fn map(m: BTreeMap<String, Value>) -> Value {
        let entries: Vec<(Arc<String>, Value)> = m.into_iter().map(|(k, v)| (Arc::new(k), v)).collect();
        Value::Map(Arc::new(MapData::from_sorted(entries)))
    }
    pub fn record(entries: Vec<(Arc<String>, Value)>) -> Value {
        Value::Map(Arc::new(MapData::from_unsorted(entries)))
    }
    pub fn record1(a: (Arc<String>, Value)) -> Value {
        Value::Map(Arc::new(MapData::Small1([a])))
    }
    pub fn record2(a: (Arc<String>, Value), b: (Arc<String>, Value)) -> Value {
        let mut arr = [a, b];
        arr.sort_by(|x, y| x.0.as_str().cmp(y.0.as_str()));
        if arr[0].0.as_str() == arr[1].0.as_str() {
            return Value::record(arr.into_iter().collect());
        }
        Value::Map(Arc::new(MapData::Small2(arr)))
    }
    pub fn record3(a: (Arc<String>, Value), b: (Arc<String>, Value), c: (Arc<String>, Value)) -> Value {
        let mut arr = [a, b, c];
        arr.sort_by(|x, y| x.0.as_str().cmp(y.0.as_str()));
        if arr[0].0.as_str() == arr[1].0.as_str() || arr[1].0.as_str() == arr[2].0.as_str() {
            return Value::record(arr.into_iter().collect());
        }
        Value::Map(Arc::new(MapData::Small3(arr)))
    }
    pub fn record4(a: (Arc<String>, Value), b: (Arc<String>, Value), c: (Arc<String>, Value), d: (Arc<String>, Value)) -> Value {
        let mut arr = [a, b, c, d];
        arr.sort_by(|x, y| x.0.as_str().cmp(y.0.as_str()));
        if arr.windows(2).any(|w| w[0].0.as_str() == w[1].0.as_str()) {
            return Value::record(arr.into_iter().collect());
        }
        Value::Map(Arc::new(MapData::Small4(arr)))
    }

    pub fn materialize_ints(&self) -> Value {
        if let Some(xs) = self.as_ints_ref() {
            Value::list(xs.iter().map(|i| Value::Int(*i)).collect())
        } else if let Some(xs) = self.as_strs_ref() {
            Value::list(xs.iter().map(|s| Value::str(s)).collect())
        } else if let Some(xs) = self.as_floats_ref() {
            Value::list(xs.iter().map(|f| Value::Num(*f)).collect())
        } else if let Some(r) = self.as_recs_ref() {
            let n = r.ncols;
            let mut rows = Vec::with_capacity(r.nrows());
            if n > 0 {
                for i in 0..r.nrows() {
                    let start = i * n;
                    rows.push(Value::recs_row_value(&r.keys, &r.flat[start..start + n]));
                }
            }
            Value::list(rows)
        } else if let Some(mx) = self.as_matrix_ref() {
            let mut rows = Vec::with_capacity(mx.nrows());
            for i in 0..mx.nrows() { rows.push(mx.row_value(i)); }
            Value::list(rows)
        } else {
            self.clone()
        }
    }

    // ---------- accessors for pattern matching ----------
    #[inline(always)]
    pub fn is_nil(&self) -> bool { tag_of(self.0) == T_NIL }
    #[inline(always)]
    pub fn as_bool(&self) -> Option<bool> {
        match tag_of(self.0) { T_TRUE => Some(true), T_FALSE => Some(false), _ => None }
    }
    #[inline(always)]
    pub fn as_int(&self) -> Option<i64> {
        let bits = self.0;
        match tag_of(bits) {
            T_INT48 => {
                let v = ((bits & PAYLOAD_MASK) << 16) as i64 >> 16;
                Some(v)
            }
            T_BIGINT => Some(*arc_raw::<i64>(bits)),
            _ => None,
        }
    }
    #[inline(always)]
    pub fn as_num(&self) -> Option<f64> {
        let t = tag_of(self.0);
        if t == T_MATRIX {
            if (self.0 & PAYLOAD_MASK) == 0 { Some(f64::NEG_INFINITY) } else { None }
        } else if t >= T_STR { None } else { Some(f64::from_bits(self.0)) }
    }
    #[inline(always)]
    pub fn as_str_ref(&self) -> Option<&str> {
        if tag_of(self.0) == T_STR { Some(arc_raw::<String>(self.0).as_str()) } else { None }
    }
    #[inline(always)]
    pub fn as_str(&self) -> Option<Arc<String>> {
        if tag_of(self.0) == T_STR { Some(clone_arc::<String>(self.0)) } else { None }
    }
    pub fn str_arc(&self) -> Option<Arc<String>> {
        if tag_of(self.0) == T_STR { Some(clone_arc::<String>(self.0)) } else { None }
    }
    #[inline(always)]
    pub fn as_list_ref(&self) -> Option<&ListData> {
        if tag_of(self.0) == T_LIST { Some(arc_raw::<ListData>(self.0)) } else { None }
    }
    #[inline(always)]
    pub fn as_list(&self) -> Option<Arc<ListData>> {
        if tag_of(self.0) == T_LIST { Some(clone_arc::<ListData>(self.0)) } else { None }
    }
    #[inline(always)]
    pub fn as_ints_ref(&self) -> Option<&Vec<i64>> {
        if tag_of(self.0) == T_INTS { Some(arc_raw::<Vec<i64>>(self.0)) } else { None }
    }
    #[inline(always)]
    pub fn as_ints(&self) -> Option<Arc<Vec<i64>>> {
        if tag_of(self.0) == T_INTS { Some(clone_arc::<Vec<i64>>(self.0)) } else { None }
    }
    #[inline(always)]
    pub fn as_strs_ref(&self) -> Option<&StrsData> {
        if tag_of(self.0) == T_STRS { Some(arc_raw::<StrsData>(self.0)) } else { None }
    }
    #[inline(always)]
    pub fn as_strs(&self) -> Option<Arc<StrsData>> {
        if tag_of(self.0) == T_STRS { Some(clone_arc::<StrsData>(self.0)) } else { None }
    }
    #[inline(always)]
    pub fn as_floats_ref(&self) -> Option<&Vec<f64>> {
        if tag_of(self.0) == T_FLOATS { Some(arc_raw::<Vec<f64>>(self.0)) } else { None }
    }
    #[inline(always)]
    pub fn as_floats(&self) -> Option<Arc<Vec<f64>>> {
        if tag_of(self.0) == T_FLOATS { Some(clone_arc::<Vec<f64>>(self.0)) } else { None }
    }
    #[inline(always)]
    pub fn as_recs_ref(&self) -> Option<&RecsData> {
        if tag_of(self.0) == T_RECS { Some(arc_raw::<RecsData>(self.0)) } else { None }
    }
    #[inline(always)]
    pub fn as_recs(&self) -> Option<Arc<RecsData>> {
        if tag_of(self.0) == T_RECS { Some(clone_arc::<RecsData>(self.0)) } else { None }
    }
    #[inline(always)]
    pub fn as_matrix_ref(&self) -> Option<&MatrixData> {
        if tag_of(self.0) == T_MATRIX && (self.0 & PAYLOAD_MASK) != 0 {
            let m = arc_raw::<MatrixData>(self.0);
            if m.bytes.is_none() && m.buf.is_none() { Some(m) } else { None }
        } else { None }
    }
    #[inline(always)]
    pub fn as_buf_ref(&self) -> Option<&Arc<std::sync::Mutex<Vec<u8>>>> {
        if tag_of(self.0) == T_MATRIX && (self.0 & PAYLOAD_MASK) != 0 {
            arc_raw::<MatrixData>(self.0).buf.as_ref()
        } else { None }
    }
    #[inline(always)]
    pub fn is_buf(&self) -> bool { self.as_buf_ref().is_some() }
    #[inline(always)]
    pub fn as_matrix(&self) -> Option<Arc<MatrixData>> {
        if tag_of(self.0) == T_MATRIX && (self.0 & PAYLOAD_MASK) != 0 {
            let m = arc_raw::<MatrixData>(self.0);
            if m.bytes.is_none() { Some(clone_arc::<MatrixData>(self.0)) } else { None }
        } else { None }
    }
    #[inline(always)]
    pub fn as_bytes_ref(&self) -> Option<&[u8]> {
        if tag_of(self.0) == T_MATRIX && (self.0 & PAYLOAD_MASK) != 0 {
            arc_raw::<MatrixData>(self.0).bytes.as_deref()
        } else { None }
    }
    #[inline(always)]
    pub fn as_map_ref(&self) -> Option<&MapData> {
        if tag_of(self.0) == T_MAP { Some(arc_raw::<MapData>(self.0)) } else { None }
    }
    #[inline(always)]
    pub fn as_map(&self) -> Option<Arc<MapData>> {
        if tag_of(self.0) == T_MAP { Some(clone_arc::<MapData>(self.0)) } else { None }
    }
    #[inline(always)]
    pub fn as_lambda_ref(&self) -> Option<&Lambda> {
        if tag_of(self.0) == T_LAMBDA { Some(arc_raw::<Lambda>(self.0)) } else { None }
    }
    #[inline(always)]
    pub fn as_lambda(&self) -> Option<Arc<Lambda>> {
        if tag_of(self.0) == T_LAMBDA { Some(clone_arc::<Lambda>(self.0)) } else { None }
    }
    #[inline(always)]
    pub fn as_native_ref(&self) -> Option<&NativeFn> {
        if tag_of(self.0) == T_NATIVE { Some(arc_raw::<NativeFn>(self.0)) } else { None }
    }
    #[inline(always)]
    pub fn as_native(&self) -> Option<Arc<NativeFn>> {
        if tag_of(self.0) == T_NATIVE { Some(clone_arc::<NativeFn>(self.0)) } else { None }
    }
    #[inline(always)]
    pub fn as_builtin_ref(&self) -> Option<&str> {
        if tag_of(self.0) == T_BUILTIN { Some(arc_raw::<String>(self.0).as_str()) } else { None }
    }
    #[inline(always)]
    pub fn as_builtin(&self) -> Option<Arc<String>> {
        if tag_of(self.0) == T_BUILTIN { Some(clone_arc::<String>(self.0)) } else { None }
    }
    pub fn is_lambda(&self) -> bool { tag_of(self.0) == T_LAMBDA }
    pub fn is_native(&self) -> bool { tag_of(self.0) == T_NATIVE }
    pub fn is_builtin(&self) -> bool { tag_of(self.0) == T_BUILTIN }
    pub fn is_list(&self) -> bool {
        let t = tag_of(self.0);
        if t == T_MATRIX { return self.as_matrix_ref().is_some(); }
        matches!(t, T_LIST | T_INTS | T_STRS | T_FLOATS | T_RECS)
    }

    pub fn truthy(&self) -> bool {
        !(self.is_nil() || self.as_bool() == Some(false))
    }

    pub fn as_f64_unchecked(&self) -> f64 {
        if let Some(i) = self.as_int() { i as f64 } else { self.as_num().unwrap_or(f64::NAN) }
    }

    pub fn type_name(&self) -> &'static str {
        if self.as_buf_ref().is_some() { return "buffer"; }
        if self.as_bytes_ref().is_some() { return "bytes"; }
        match tag_of(self.0) {
            T_NIL => "nil",
            T_TRUE | T_FALSE => "bool",
            T_INT48 | T_BIGINT | 0..=0xFFF0 if self.as_int().is_some() || self.as_num().is_some() => "number",
            T_STR => "string",
            T_LIST | T_INTS | T_STRS | T_FLOATS | T_RECS | T_MATRIX => "list",
            T_MAP => "map",
            T_LAMBDA | T_NATIVE | T_BUILTIN => "fn",
            _ => "number",
        }
    }

    pub fn display(&self) -> String {
        if let Some(i) = self.as_int() { return i.to_string(); }
        if let Some(b) = self.as_bool() { return b.to_string(); }
        if self.is_nil() { return "nil".into(); }
        if let Some(n) = self.as_num() {
            return if n.fract() == 0.0 && n.abs() < 1e15 { format!("{}", n as i64) } else { format!("{n}") };
        }
        if let Some(s) = self.as_str_ref() { return s.to_string(); }
        if let Some(b) = self.as_bytes_ref() { return format!("b\"{}\"", base64_encode(b)); }
        if let Some(b) = self.as_buf_ref() { return format!("buf<{}>", b.lock().map(|g| g.len()).unwrap_or(0)); }
        if let Some(xs) = self.as_list_ref() {
            return format!("[{}]", xs.iter().map(|v| v.display()).collect::<Vec<_>>().join(", "));
        }
        if let Some(xs) = self.as_ints_ref() {
            return format!("[{}]", xs.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(", "));
        }
        if let Some(xs) = self.as_strs_ref() {
            return format!("[{}]", xs.iter().map(|s| format!("\"{}\"", s)).collect::<Vec<_>>().join(", "));
        }
        if let Some(xs) = self.as_floats_ref() {
            return format!("[{}]", xs.iter().map(|n| if n.fract() == 0.0 && n.abs() < 1e15 { format!("{}", *n as i64) } else { format!("{n}") }).collect::<Vec<_>>().join(", "));
        }
        if let Some(mx) = self.as_matrix_ref() {
            let mut parts = Vec::new();
            for i in 0..mx.nrows() { parts.push(mx.row_value(i).display()); }
            return format!("[{}]", parts.join(", "));
        }
        if let Some(r) = self.as_recs_ref() {
            let n = r.ncols;
            let mut parts = Vec::new();
            if n > 0 {
                for i in 0..r.nrows() {
                    let row = Value::recs_row_value(&r.keys, &r.flat[i * n..i * n + n]);
                    parts.push(row.display());
                }
            }
            return format!("[{}]", parts.join(", "));
        }
        if let Some(m) = self.as_map_ref() {
            return format!("{{{}}}", m.iter().map(|(k, v)| format!("{k}: {}", v.display())).collect::<Vec<_>>().join(", "));
        }
        if self.is_lambda() || self.is_native() { return "<fn>".into(); }
        if let Some(n) = self.as_builtin_ref() { return format!("<builtin {n}>"); }
        "nil".into()
    }

    pub fn to_json(&self) -> Result<String, String> {
        if self.is_nil() { return Ok("null".into()); }
        if let Some(b) = self.as_bool() { return Ok(b.to_string()); }
        if let Some(i) = self.as_int() { return Ok(i.to_string()); }
        if let Some(n) = self.as_num() {
            if !n.is_finite() { return Err("non-finite number in json".into()); }
            return if n.fract() == 0.0 && n.abs() < 1e15 { Ok(format!("{}", n as i64)) } else { Ok(format!("{n}")) };
        }
        if let Some(s) = self.as_str_ref() { return Ok(json_quote(s)); }
        if let Some(b) = self.as_bytes_ref() { return Ok(json_quote(&base64_encode(b))); }
        if let Some(b) = self.as_buf_ref() { return Ok(json_quote(&base64_encode(&b.lock().unwrap()))); }
        if let Some(xs) = self.as_list_ref() {
            let mut parts = Vec::new();
            for x in xs.iter() { parts.push(x.to_json()?); }
            return Ok(format!("[{}]", parts.join(",")));
        }
        if let Some(xs) = self.as_ints_ref() {
            let mut parts = Vec::new();
            for x in xs.iter() { parts.push(x.to_string()); }
            return Ok(format!("[{}]", parts.join(",")));
        }
        if let Some(xs) = self.as_strs_ref() {
            let mut parts = Vec::new();
            for x in xs.iter() { parts.push(json_quote(x)); }
            return Ok(format!("[{}]", parts.join(",")));
        }
        if let Some(xs) = self.as_floats_ref() {
            let mut parts = Vec::new();
            for n in xs.iter() {
                if !n.is_finite() { return Err("non-finite number in json".into()); }
                parts.push(if n.fract() == 0.0 && n.abs() < 1e15 { format!("{}", *n as i64) } else { format!("{n}") });
            }
            return Ok(format!("[{}]", parts.join(",")));
        }
        if let Some(mx) = self.as_matrix_ref() {
            let mut parts = Vec::new();
            for i in 0..mx.nrows() { parts.push(mx.row_value(i).to_json()?); }
            return Ok(format!("[{}]", parts.join(",")));
        }
        if let Some(r) = self.as_recs_ref() {
            let n = r.ncols;
            let mut parts = Vec::new();
            if n > 0 {
                for i in 0..r.nrows() {
                    let row = Value::recs_row_value(&r.keys, &r.flat[i * n..i * n + n]);
                    parts.push(row.to_json()?);
                }
            }
            return Ok(format!("[{}]", parts.join(",")));
        }
        if let Some(m) = self.as_map_ref() {
            let mut parts = Vec::new();
            for (k, v) in m.iter() { parts.push(format!("{}:{}", json_quote(k), v.to_json()?)); }
            return Ok(format!("{{{}}}", parts.join(",")));
        }
        Err("cannot json-encode a function".into())
    }
}

pub trait IntoAilStr { fn into_ail_str(self) -> String; }
impl IntoAilStr for &str { fn into_ail_str(self) -> String { self.to_string() } }
impl IntoAilStr for String { fn into_ail_str(self) -> String { self } }
impl IntoAilStr for &String { fn into_ail_str(self) -> String { self.clone() } }
impl IntoAilStr for Arc<String> { fn into_ail_str(self) -> String { (*self).clone() } }
impl IntoAilStr for &Arc<String> { fn into_ail_str(self) -> String { (**self).clone() } }

pub fn base64_encode(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(A[((n >> 18) & 63) as usize] as char);
        out.push(A[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { A[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { A[(n & 63) as usize] as char } else { '=' });
    }
    out
}

pub fn json_quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// ---------- minimal JSON parser ----------
pub fn parse_json(src: &str) -> Result<Value, String> {
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    let v = parse_json_value(&chars, &mut i)?;
    skip_ws(&chars, &mut i);
    if i != chars.len() { return Err("trailing characters in json".into()); }
    Ok(v)
}

fn skip_ws(c: &[char], i: &mut usize) {
    while *i < c.len() && c[*i].is_whitespace() { *i += 1; }
}

fn parse_json_value(c: &[char], i: &mut usize) -> Result<Value, String> {
    skip_ws(c, i);
    if *i >= c.len() { return Err("unexpected end of json".into()); }
    match c[*i] {
        '"' => Ok(Value::str(parse_json_str(c, i)?)),
        '[' => {
            *i += 1;
            let mut xs = Vec::new();
            skip_ws(c, i);
            if *i < c.len() && c[*i] == ']' { *i += 1; return Ok(Value::list(xs)); }
            loop {
                xs.push(parse_json_value(c, i)?);
                skip_ws(c, i);
                if *i < c.len() && c[*i] == ',' { *i += 1; continue; }
                if *i < c.len() && c[*i] == ']' { *i += 1; break; }
                return Err("bad json array".into());
            }
            Ok(Value::list(xs))
        }
        '{' => {
            *i += 1;
            let mut m = BTreeMap::new();
            skip_ws(c, i);
            if *i < c.len() && c[*i] == '}' { *i += 1; return Ok(Value::map(m)); }
            loop {
                skip_ws(c, i);
                if *i >= c.len() || c[*i] != '"' { return Err("json object key must be a string".into()); }
                let k = parse_json_str(c, i)?;
                skip_ws(c, i);
                if *i >= c.len() || c[*i] != ':' { return Err("expected ':' in json object".into()); }
                *i += 1;
                let v = parse_json_value(c, i)?;
                m.insert(k, v);
                skip_ws(c, i);
                if *i < c.len() && c[*i] == ',' { *i += 1; continue; }
                if *i < c.len() && c[*i] == '}' { *i += 1; break; }
                return Err("bad json object".into());
            }
            Ok(Value::map(m))
        }
        't' if c[*i..].starts_with(&['t', 'r', 'u', 'e']) => { *i += 4; Ok(Value::Bool(true)) }
        'f' if c[*i..].starts_with(&['f', 'a', 'l', 's', 'e']) => { *i += 5; Ok(Value::Bool(false)) }
        'n' if c[*i..].starts_with(&['n', 'u', 'l', 'l']) => { *i += 4; Ok(Value::Nil) }
        _ => {
            let st = *i;
            if c[*i] == '-' { *i += 1; }
            while *i < c.len() && (c[*i].is_ascii_digit() || c[*i] == '.' || c[*i] == 'e' || c[*i] == 'E' || c[*i] == '+' || c[*i] == '-') { *i += 1; }
            let t: String = c[st..*i].iter().collect();
            if !t.contains('.') && !t.contains('e') && !t.contains('E') {
                if let Ok(v) = t.parse::<i64>() { return Ok(Value::Int(v)); }
            }
            t.parse::<f64>().map(Value::Num).map_err(|_| format!("bad json number: {t}"))
        }
    }
}

fn parse_json_str(c: &[char], i: &mut usize) -> Result<String, String> {
    *i += 1; // opening quote
    let mut s = String::new();
    while *i < c.len() {
        let ch = c[*i];
        *i += 1;
        match ch {
            '"' => return Ok(s),
            '\\' => {
                if *i >= c.len() { return Err("unterminated json escape".into()); }
                let e = c[*i];
                *i += 1;
                match e {
                    'n' => s.push('\n'), 't' => s.push('\t'), 'r' => s.push('\r'),
                    '"' => s.push('"'), '\\' => s.push('\\'), '/' => s.push('/'),
                    'u' => {
                        if *i + 4 > c.len() { return Err("bad \\u escape".into()); }
                        let hex: String = c[*i..*i + 4].iter().collect();
                        *i += 4;
                        let code = u32::from_str_radix(&hex, 16).map_err(|_| "bad \\u escape".to_string())?;
                        s.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                    }
                    other => s.push(other),
                }
            }
            other => s.push(other),
        }
    }
    Err("unterminated json string".into())
}

// ---------- contract / type matching ----------
impl TypeExpr {
    pub fn matches(&self, v: &Value) -> bool {
        match self {
            TypeExpr::Any => true,
            TypeExpr::Number => v.as_int().is_some() || v.as_num().is_some(),
            TypeExpr::String => v.as_str_ref().is_some(),
            TypeExpr::Bytes => v.as_bytes_ref().is_some(),
            TypeExpr::Buffer => v.as_buf_ref().is_some(),
            TypeExpr::Named(_) => false, // aliases are expanded at load time; unresolved names never match
            TypeExpr::Bool => v.as_bool().is_some(),
            TypeExpr::Nil => v.is_nil(),
            TypeExpr::List(None) => v.is_list(),
            TypeExpr::List(Some(t)) => {
                if let Some(xs) = v.as_list_ref() { xs.iter().all(|x| t.matches(x)) }
                else if let Some(xs) = v.as_ints_ref() { xs.iter().all(|i| t.matches(&Value::Int(*i))) }
                else if let Some(xs) = v.as_strs_ref() { xs.iter().all(|s| t.matches(&Value::str(s))) }
                else if let Some(xs) = v.as_floats_ref() { xs.iter().all(|f| t.matches(&Value::Num(*f))) }
                else if let Some(r) = v.as_recs_ref() {
                    let n = r.ncols;
                    (0..r.nrows()).all(|i| t.matches(&Value::recs_row_value(&r.keys, &r.flat[i * n..i * n + n])))
                }
                else if let Some(mx) = v.as_matrix_ref() {
                    (0..mx.nrows()).all(|i| t.matches(&mx.row_value(i)))
                }
                else { false }
            }
            TypeExpr::Map(None) => v.as_map_ref().is_some(),
            TypeExpr::Map(Some((kt, vt))) => {
                if let Some(m) = v.as_map_ref() { m.iter().all(|(k, val)| kt.matches(&Value::str(k.clone())) && vt.matches(val)) } else { false }
            }
            TypeExpr::Record(fields) => {
                if let Some(m) = v.as_map_ref() { fields.iter().all(|(f, t)| m.get(f).map(|x| t.matches(x)).unwrap_or(false)) } else { false }
            }
            TypeExpr::Interface(members) => {
                if let Some(m) = v.as_map_ref() {
                    members.iter().all(|mem| match mem {
                        crate::ast::InterfaceMember::Field(f, t) => m.get(f).map(|x| t.matches(x)).unwrap_or(false),
                        crate::ast::InterfaceMember::Embed(_) => false,
                    })
                } else { false }
            }
            TypeExpr::Fn(params, _) => {
                if let Some(l) = v.as_lambda_ref() {
                    l.params.len() == params.len()
                } else if let Some(name) = v.as_builtin_ref() {
                    match crate::eval::builtin_arity(name) {
                        Some((lo, hi)) => params.len() >= lo && (hi == usize::MAX || params.len() <= hi),
                        None => false,
                    }
                } else if let Some(nf) = v.as_native_ref() {
                    nf.arity().map(|a| a == params.len()).unwrap_or(true)
                } else {
                    false
                }
            }
            TypeExpr::Union(parts) => parts.iter().any(|p| p.matches(v)),
            TypeExpr::Optional(t) => v.is_nil() || t.matches(v),
        }
    }
}
