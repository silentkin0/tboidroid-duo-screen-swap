//! The whole game: translated once, on several threads, and kept in a file; anything else, when it is first needed.
use super::*;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// Raise it when the code changes: files made by another version are not used.
const VERSION: u32 = 3;
pub const TEXT: (u32, u32) = (0x401000, 0xb3a014);
pub const SLOTS: usize = 65536;

pub struct Game { pub img: Image, pub isa: Arc<dyn TargetIsa>, starts: HashSet<u32>, slot: Mutex<HashMap<u32, u32>>, hooks: HashMap<u32, u32> }
impl Host for Game {
    fn is_start(&self, va: u32) -> bool { self.starts.contains(&va) }
    fn slot(&self, va: u32) -> Option<u32> { let mut s = self.slot.lock().unwrap(); let n = s.len() as u32; match s.get(&va) { Some(&i) => Some(i), None if (n as usize) < SLOTS && va >= TEXT.0 && va < TEXT.1 => { s.insert(va, n); Some(n) } None => None } }
    fn hook(&self, va: u32) -> Option<u32> { self.hooks.get(&va).copied() }
}
fn tr(g: &Game, va: u32) -> Result<Code, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| translate(&g.img, &*g.isa, va, TEXT.0, TEXT.1, g))).unwrap_or_else(|_| Err("panic".into()))
}

static G: OnceLock<Game> = OnceLock::new();
static SYMS: OnceLock<Syms> = OnceLock::new();
static DONE: AtomicU32 = AtomicU32::new(0);
static LAST: Mutex<String> = Mutex::new(String::new());

fn hash(g: &Game) -> u64 {                                            // of the program, the starts and the hooks (FNV-1a)
    let mut h = 0xcbf29ce484222325u64;
    let mut add = |b: &[u8]| for c in b.chunks(8) { let mut w = [0u8; 8]; w[..c.len()].copy_from_slice(c); h = (h ^ u64::from_le_bytes(w)).wrapping_mul(0x100000001b3); h ^= h >> 29; };
    add(&VERSION.to_le_bytes()); add(&g.img.data);
    let mut v: Vec<u32> = g.starts.iter().copied().collect(); v.sort(); for x in v { add(&x.to_le_bytes()); }
    let mut v: Vec<(u32, u32)> = g.hooks.iter().map(|x| (*x.0, *x.1)).collect(); v.sort(); for x in v { add(&x.0.to_le_bytes()); add(&x.1.to_le_bytes()); }
    h
}

/// Where functions start, found in the program itself: what it calls, and the addresses of code kept in its data or its
/// instructions. One missed or one too many changes nothing: code is translated from any address when it is needed.
pub fn find_starts(img: &Image) -> HashSet<u32> {
    let text = img.bytes(TEXT.0, (TEXT.1 - TEXT.0) as usize); let mut out = HashSet::new();
    let at = |va: u32| text.get(va.wrapping_sub(TEXT.0) as usize).copied();
    let good = |va: u32, strict: bool| { let Some(c) = at(va) else { return false }; if matches!(c, 0xcc | 0x00) { return false; } if !strict && c == 0xff && at(va + 1) == Some(0x25) { return true; }
        let (a, b, r3) = (at(va.wrapping_sub(1)).unwrap_or(0xcc), at(va.wrapping_sub(2)).unwrap_or(0xcc), at(va.wrapping_sub(3)).unwrap_or(0));
        let end = a == 0xcc || a == 0xc3 || (r3 == 0xc2 && a == 0) || (a == 0x90 && (strict || b != 0x90)); if strict { va % 16 == 0 && end } else { va % 16 == 0 || end } };
    for k in 0..text.len().saturating_sub(5) {
        if text[k] == 0xe8 { let r = i32::from_le_bytes(text[k + 1..k + 5].try_into().unwrap()); let t = (TEXT.0 + k as u32 + 5).wrapping_add(r as u32); if t >= TEXT.0 && t < TEXT.1 && good(t, false) { out.insert(t); } }
        let v = u32::from_le_bytes(text[k..k + 4].try_into().unwrap()); if v >= TEXT.0 && v < TEXT.1 && good(v, true) { out.insert(v); }
    }
    for (va, d) in img.segments() { if va + d.len() as u32 > TEXT.1 { for w in d[(va.wrapping_neg() % 4) as usize % d.len().max(1)..].chunks_exact(4) { let v = u32::from_le_bytes(w.try_into().unwrap()); if v >= TEXT.0 && v < TEXT.1 && good(v, true) { out.insert(v); } } } }
    out
}

/// The program and the hooks (pairs: address, where to go on).
#[no_mangle]
pub unsafe extern "C" fn td_init(segs: *const u8, len: usize, hooks: *const u32, nh: usize) {
    std::panic::set_hook(Box::new(|_| {}));
    let h = std::slice::from_raw_parts(hooks, 2 * nh);
    let img = Image::new(std::slice::from_raw_parts(segs, len).to_vec()); let starts = find_starts(&img);
    let _ = G.set(Game { img, isa: isa(None), starts, slot: Mutex::default(), hooks: h.chunks(2).map(|x| (x[0], x[1])).collect() });
}
/// How many functions there are.
#[no_mangle]
pub extern "C" fn td_total() -> u32 { G.get().map_or(0, |g| g.starts.len() as u32) }
/// How many functions are done, to show it.
#[no_mangle]
pub extern "C" fn td_progress() -> u32 { DONE.load(Relaxed) }

/* the file: "TDJIT", version, hash, counts; the slots; (address, offset, length) of each function; the relocations; the code */
unsafe fn cstr<'a>(p: *const libc::c_char) -> &'a str { std::ffi::CStr::from_ptr(p).to_str().unwrap_or("") }

/// Makes the file if it is not there or is for something else. Returns how many functions could not be translated, or -1.
#[no_mangle]
pub unsafe extern "C" fn td_make(path: *const libc::c_char, threads: u32) -> i32 {
    let g = G.get().unwrap(); let path = cstr(path); let want = hash(g);
    if let Ok(mut f) = std::fs::File::open(path) { use std::io::Read; let mut h = [0u8; 16]; if f.read_exact(&mut h).is_ok() && &h[..8] == b"TDJIT001" && h[8..] == want.to_le_bytes() { return 0; } }
    let mut v: Vec<u32> = g.starts.iter().copied().filter(|x| *x >= TEXT.0 && *x < TEXT.1).collect(); v.sort();
    let next = AtomicUsize::new(0); let out: Mutex<Vec<(u32, Code)>> = Mutex::default(); let bad = AtomicU32::new(0); DONE.store(0, Relaxed);
    std::thread::scope(|s| for _ in 0..threads.max(1) { let _ = std::thread::Builder::new().stack_size(32 << 20).spawn_scoped(s, || loop {
        let k = next.fetch_add(1, Relaxed); if k >= v.len() { break; }
        match tr(g, v[k]) { Ok(c) => out.lock().unwrap().push((v[k], c)), Err(_) => { bad.fetch_add(1, Relaxed); } }
        DONE.fetch_add(1, Relaxed);
    }); });
    let mut out = out.into_inner().unwrap(); out.sort_by_key(|x| x.0);
    let slot = g.slot.lock().unwrap(); let mut sv = vec![0u32; slot.len()]; for (a, i) in slot.iter() { sv[*i as usize] = *a; } drop(slot);
    let (mut tab, mut rel, mut code) = (vec![], vec![], Vec::with_capacity(80 << 20));
    for (va, c) in &out { while code.len() % 16 != 0 { code.push(0u8); } let o = code.len() as u32; for x in [*va, o, c.bytes.len() as u32] { tab.extend(x.to_le_bytes()); } for (a, id) in &c.relocs { rel.extend((o + a).to_le_bytes()); rel.push(*id); } code.extend(&c.bytes); }
    let mut h = Vec::with_capacity(48); h.extend(b"TDJIT001"); h.extend(want.to_le_bytes()); for x in [sv.len(), out.len(), rel.len() / 5, code.len()] { h.extend((x as u32).to_le_bytes()); } 
    let tmp = format!("{path}.tmp");
    let w = || -> std::io::Result<()> { use std::io::Write; let mut f = std::fs::File::create(&tmp)?; f.write_all(&h)?; for x in &sv { f.write_all(&x.to_le_bytes())?; } f.write_all(&tab)?; f.write_all(&rel)?; f.write_all(&code)?; f.sync_all()?; std::fs::rename(&tmp, path) };
    if w().is_err() { let _ = std::fs::remove_file(&tmp); return -1; }
    bad.load(Relaxed) as i32
}

unsafe fn put(code: &mut [u8]) -> *const u8 {                          // executable memory, never writable at the same time
    let n = (code.len() + 4095) & !4095;
    let p = libc::mmap(std::ptr::null_mut(), n, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) as *mut u8;
    if p as isize == -1 { return std::ptr::null(); }
    std::ptr::copy_nonoverlapping(code.as_ptr(), p, code.len());
    if libc::mprotect(p as *mut _, n, libc::PROT_READ | libc::PROT_EXEC) != 0 { return std::ptr::null(); }
    #[cfg(target_arch = "aarch64")] { extern "C" { fn __clear_cache(a: *mut u8, b: *mut u8); } __clear_cache(p, p.add(code.len())); }
    p
}
/// Loads the file: `add(address, code)` for each function, `slot(n, address)` for each slot. Returns the functions, or -1.
#[no_mangle]
pub unsafe extern "C" fn td_load(path: *const libc::c_char, syms: *const u64, add: extern "C" fn(u32, *const u8), slot: extern "C" fn(u32, u32)) -> i32 {
    let g = G.get().unwrap(); let s: Syms = std::slice::from_raw_parts(syms, 6).try_into().unwrap(); let _ = SYMS.set(s);
    let Ok(d) = std::fs::read(cstr(path)) else { return -1 };
    let u = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
    if d.len() < 32 || &d[..8] != b"TDJIT001" || d[8..16] != hash(g).to_le_bytes() { return -1; }
    let (ns, nf, nr, nc) = (u(16) as usize, u(20) as usize, u(24) as usize, u(28) as usize);
    let (a, b, c) = (32 + 4 * ns, 32 + 4 * ns + 12 * nf, 32 + 4 * ns + 12 * nf + 5 * nr); if d.len() != c + nc { return -1; }
    { let mut m = g.slot.lock().unwrap(); m.clear(); for i in 0..ns { let v = u(32 + 4 * i); m.insert(v, i as u32); slot(i as u32, v); } }
    let mut code = d[c..].to_vec();
    let rel: Vec<(u32, u8)> = (0..nr).map(|i| (u(b + 5 * i), d[b + 5 * i + 4])).collect(); patch(&mut code, &rel, &s);
    let p = put(&mut code); if p.is_null() { return -1; }
    for i in 0..nf { add(u(a + 12 * i), p.add(u(a + 12 * i + 4) as usize)); }
    nf as i32
}
/// One function, or the rest of one from the middle, now. `slot` for the slots it adds. Null: it cannot be.
#[no_mangle]
pub unsafe extern "C" fn td_one(va: u32, slot: extern "C" fn(u32, u32)) -> *const u8 {
    let (g, s) = (G.get().unwrap(), SYMS.get().unwrap()); let before = g.slot.lock().unwrap().len();
    match tr(g, va) {
        Ok(mut c) => { patch(&mut c.bytes, &c.relocs, s); for (a, i) in g.slot.lock().unwrap().iter() { if *i as usize >= before { slot(*i, *a); } } put(&mut c.bytes) }
        Err(e) => { *LAST.lock().unwrap() = e; std::ptr::null() }
    }
}
/// Why td_one could not.
#[no_mangle]
pub unsafe extern "C" fn td_why(buf: *mut u8, cap: usize) { let e = LAST.lock().unwrap(); let n = e.len().min(cap - 1); std::ptr::copy_nonoverlapping(e.as_ptr(), buf, n); *buf.add(n) = 0; }
