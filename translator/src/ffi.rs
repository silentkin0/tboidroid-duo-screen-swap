//! For the comparator (C): translate into executable memory.
use super::*;
use std::sync::OnceLock;
struct W { img: Image, starts: std::collections::HashSet<u32>, syms: Syms, isa: Arc<dyn TargetIsa> }
impl Host for W { fn is_start(&self, va: u32) -> bool { self.starts.contains(&va) } fn slot(&self, _: u32) -> Option<u32> { None } fn hook(&self, _: u32) -> Option<u32> { None } }
unsafe impl Send for W {} unsafe impl Sync for W {}
static S: OnceLock<W> = OnceLock::new();
#[no_mangle]
pub unsafe extern "C" fn trad_init(segs: *const u8, len: usize, starts: *const u32, n: usize, base: u64, call: u64, jump: u64) {
    let _ = S.set(W { img: Image::new(std::slice::from_raw_parts(segs, len).to_vec()), starts: std::slice::from_raw_parts(starts, n).iter().copied().collect(), syms: [base, 0, call, jump, 0, call], isa: isa(None) });
}
/// The code of a function, or null and why in `err`.
#[no_mangle]
pub unsafe extern "C" fn trad_fn(entry: u32, lo: u32, hi: u32, size: *mut u32, insns: *mut u32, err: *mut u8, cap: usize) -> *const u8 {
    let w = S.get().unwrap();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| translate(&w.img, &*w.isa, entry, lo, hi, w))).unwrap_or_else(|_| Err("panico".into()));
    match r {
        Ok(mut c) => {
            patch(&mut c.bytes, &c.relocs, &w.syms);
            *size = c.bytes.len() as u32; *insns = c.insns as u32;
            let p = libc::mmap(std::ptr::null_mut(), c.bytes.len(), libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) as *mut u8;
            std::ptr::copy_nonoverlapping(c.bytes.as_ptr(), p, c.bytes.len());
            libc::mprotect(p as *mut _, c.bytes.len(), libc::PROT_READ | libc::PROT_EXEC);
            #[cfg(target_arch = "aarch64")] { extern "C" { fn __clear_cache(a: *mut u8, b: *mut u8); } __clear_cache(p, p.add(c.bytes.len())); }
            p
        }
        Err(e) => { let b = e.as_bytes(); let n = b.len().min(cap - 1); std::ptr::copy_nonoverlapping(b.as_ptr(), err, n); *err.add(n) = 0; std::ptr::null() }
    }
}
