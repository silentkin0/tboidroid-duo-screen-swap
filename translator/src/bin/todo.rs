//! todo <isaac.segs.bin> <inicios.txt> [triple]: el juego entero, para contar fallos, tiempo y tamaño
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::{collections::{HashMap, HashSet}, sync::Mutex, time::Instant};
struct H(HashSet<u32>);
impl trad::Host for H { fn is_start(&self, va: u32) -> bool { self.0.contains(&va) } fn slot(&self, va: u32) -> Option<u32> { Some(va & 0xffff) } fn hook(&self, _: u32) -> Option<u32> { None } }
fn main() {
    let a: Vec<String> = std::env::args().collect();
    std::panic::set_hook(Box::new(|_| {}));
    let img = trad::Image::new(std::fs::read(&a[1]).unwrap());
    let v: Vec<u32> = std::fs::read_to_string(&a[2]).unwrap().lines().map(|l| u32::from_str_radix(l, 16).unwrap()).collect();
    let v = if std::env::var("PROPIOS").is_ok() { let t = Instant::now(); let f = trad::game::find_starts(&img); let r: HashSet<u32> = v.iter().copied().collect();
        println!("{} comienzos encontrados en {:.2} s; de los {} conocidos estan {}; de mas {}", f.len(), t.elapsed().as_secs_f64(), r.len(), r.intersection(&f).count(), f.difference(&r).count());
        let mut q: Vec<_> = r.difference(&f).copied().collect(); q.sort(); println!("faltan p.ej. {:08x?}", q.iter().step_by(q.len() / 12 + 1).collect::<Vec<_>>());
        let mut q: Vec<_> = f.difference(&r).copied().collect(); q.sort(); println!("de mas p.ej. {:08x?}", q.iter().step_by(q.len() / 12 + 1).collect::<Vec<_>>()); let mut f: Vec<u32> = f.into_iter().collect(); f.sort(); f } else { v };
    let s = H(v.iter().copied().collect());
    let isa = trad::isa(a.get(3).map(|x| x.as_str()));
    let (next, bytes, ins, good) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
    let bad = Mutex::new(HashMap::<String, Vec<u32>>::new());
    let t = Instant::now(); let slow = Mutex::new(vec![]);
    let n = std::env::var("HILOS").ok().and_then(|x| x.parse().ok()).unwrap_or(std::thread::available_parallelism().unwrap().get());
    std::thread::scope(|sc| for _ in 0..n { std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(sc, || loop {
        let k = next.fetch_add(1, Relaxed); if k >= v.len() { break; } let t1 = Instant::now();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| trad::translate(&img, &*isa, v[k], 0x401000, 0xb3a014, &s))).unwrap_or_else(|_| Err("panico".into()));
        let d = t1.elapsed().as_secs_f64(); if d > 1.0 { slow.lock().unwrap().push((d, v[k])); }
        match r { Ok(c) => { good.fetch_add(1, Relaxed); bytes.fetch_add(c.bytes.len(), Relaxed); ins.fetch_add(c.insns, Relaxed); for e in c.traps { let (e, a) = e.rsplit_once(" @").unwrap(); let m = e.split(" ").take(3).collect::<Vec<_>>().join(" "); bad.lock().unwrap().entry(m).or_default().push(u32::from_str_radix(a, 16).unwrap()); } } Err(e) => { let e = e.split(" en 0").next().unwrap().to_string(); bad.lock().unwrap().entry(e).or_default().push(v[k]); } }
    }).unwrap(); });
    println!("{} de {} en {:.1} s con {n} hilos; {:.1} MB, {} instrucciones", good.into_inner(), v.len(), t.elapsed().as_secs_f64(), bytes.into_inner() as f64 / 1e6, ins.into_inner());
    let mut b: Vec<_> = bad.into_inner().unwrap().into_iter().collect(); b.sort_by_key(|x| std::cmp::Reverse(x.1.len()));
    for (e, f) in b { println!("  {:5} {e}  p.ej. {:08x?}", f.len(), &f[..f.len().min(4)]); }
    let mut s = slow.into_inner().unwrap(); s.sort_by(|a, b| b.0.total_cmp(&a.0)); println!("lentas: {:?}", s.iter().take(6).map(|x| format!("{:08x} {:.1}s", x.1, x.0)).collect::<Vec<_>>());
}
