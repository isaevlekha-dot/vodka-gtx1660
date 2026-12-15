//! Synthetic CPU-only A/B. No game files, GPU, user settings or hooks.
#[path = "../../../crates/larp-gpu/src/ambient_roles.rs"]
mod ambient_roles;
#[path = "../../../crates/larp-gpu/src/pipeline/bind_shape.rs"]
mod bind_shape;
// Exercise the precise pure helpers used by the production audio/GPU paths;
// no DLLs, real GPU, title or live Windows audio session are needed.
#[cfg(test)]
#[path = "../../../crates/larp-hle/src/modules/dsp/blocks.rs"]
mod dsp_blocks;
#[cfg(test)]
#[path = "../../../crates/larp-gpu/src/fsr/dispatch_plan.rs"]
mod dispatch_plan;
#[cfg(test)]
#[path = "../../../crates/larp-gpu/src/xess/history.rs"]
mod xess_history;
#[cfg(test)]
#[path = "../../../crates/larp-gpu/src/host/frame_intervals.rs"]
mod frame_intervals;
#[cfg(test)]
#[path = "../../../crates/larp-gpu/src/list/batch.rs"]
mod batch;
#[cfg(test)]
mod batch_allocations;
use ambient_roles::Role;
use bind_shape::{BindNeeds, BindShape, MAX_ARGS, MAX_TABLES};
use std::hint::black_box;
use std::time::Instant;
use std::fmt::Write as _;

fn rng(state: &mut u64) -> u64 {
    *state ^= *state << 13; *state ^= *state >> 7; *state ^= *state << 17; *state
}
fn legacy_role(v: &[u8]) -> Option<Role> {
    let has = |n: &[u8]| v.windows(n.len()).any(|w| w == n);
    const M: &[u8] = b"CS_RayMiss_";
    if has(b"CS_ScreenProbes_TemporalResolve") { Some(Role::Resolve) }
    else if has(b"CS_CacheScreenSpaceRadiance") { Some(Role::Radiance) }
    else if v.windows(M.len()+9).any(|w| w.starts_with(M) &&
         w[M.len()..M.len()+8].iter().all(u8::is_ascii_hexdigit) && w[M.len()+8]==b'_') {
         Some(Role::Miss)
    } else { None }
}
fn corpus() -> Vec<Vec<u8>> {
    let mut seed=0x1234567843;
    let names:[&[u8];6]=[b"CS_PlainShader_01234567", b"CS_ScreenProbes_TemporalResolve", b"CS_CacheScreenSpaceRadiance",
                          b"CS_RayMiss_DEadbeEf_", b"CS_RayMiss_0123oo78_", b"S_C_S_"];
    (0..96).map(|i| {
        let size=2048+(rng(&mut seed) as usize)%24576;
        let mut v=(0..size).map(|_|rng(&mut seed) as u8).collect::<Vec<_>>();
        for k in 0..1+(i%4) {
            let name=if i%19==0 {names[(k+1)%6]} else {names[(k%2)*5]};
            let off=(rng(&mut seed) as usize)%(size-name.len()+1);
            v[off..off+name.len()].copy_from_slice(name);
        }
        v
    }).collect()
}

struct S {
    ls:bool, srvs:Vec<u8>, tv:Vec<u8>, bu:Option<Vec<u8>>, uav:bool, cb:Vec<u8>, prepared:BindShape,
}
impl S {
    fn slots(&self)->impl Iterator<Item=u8>+'_{self.srvs.iter().chain(&self.tv)
        .chain(self.bu.iter().flatten()).chain(&self.cb).copied()}
    fn finish(mut self)->Self{
        let p=BindShape::new(self.ls,self.srvs.len(),self.tv.len(),self.bu.is_some(),self.uav,self.cb.len(),self.slots());
        self.prepared=p;self
    }
    fn old_views(&self)->bool{!self.tv.is_empty()||self.bu.is_some()||self.uav}
}
struct Pipe { stages:Vec<S>, bits:BindNeeds }
fn layouts()->Vec<Pipe>{
    let mut seed=0x31415926535;
    (0..256).map(|id|{
        let stages=(0..1+(id%4!=0) as usize).map(|stage|{
            let ls=rng(&mut seed)%4==0;
            let count=2+(rng(&mut seed)%11) as usize;
            let width=if (id+stage)%31==0 {6} else {1+(rng(&mut seed)%3) as usize};
            let mut slots=|| (0..count).map(|_|(rng(&mut seed)%width as u64) as u8).collect::<Vec<_>>();
            S{ls, srvs:if id%4==0{vec![]}else{slots()}, tv:if id%5==0{vec![3]}else{vec![]},
              bu:if id%3==0{Some(slots())}else{None},uav:id%9==0,cb:if id%7==0{vec![1,1]}else{vec![]},
              prepared:BindShape::EMPTY}.finish()
        }).collect::<Vec<_>>();
        let bits=stages.iter().fold(BindNeeds::default(),|a,s|a.merge(s.prepared.needs));
        Pipe{stages,bits}
    }).collect()
}

#[derive(Clone,Copy,Default,PartialEq,Debug,Eq)]
struct Snapshot { slot:u8,addr:u64,version:u32 }
fn live_slot(seq:u32,slot:u8)->Option<Snapshot>{
    // Exercise live lookups including failed snapshots on a missing binding.
    let idx=u32::from(slot);
    if seq.wrapping_mul(17).wrapping_add(idx)%193==0{return None;}
    Some(Snapshot{slot,addr:0x1000+u64::from(seq ^ idx)*32,version:(seq>>4).wrapping_add(idx)})
}
type Snap=([Snapshot;MAX_TABLES],usize);
fn old_snap(stage:&S,seq:u32)->Option<Snap>{
    let mut a=[Snapshot::default();MAX_TABLES];let mut n=0;
    for slot in stage.slots(){if a[..n].iter().any(|s|s.slot==slot){continue;}
        if n==MAX_TABLES{return None} a[n]=live_slot(seq,slot)?;n+=1}
    Some((a,n))
}
fn new_snap(slots:&[u8],seq:u32)->Option<Snap>{
    let mut a=[Snapshot::default();MAX_TABLES];
    for (dst,&slot) in a.iter_mut().zip(slots){*dst=live_slot(seq,slot)?;}
    Some((a,slots.len()))
}
fn old_eligible(s:&S)->bool{
    !s.uav && (1..=MAX_ARGS).contains(&(s.srvs.len()+s.tv.len()+usize::from(s.bu.is_some())+s.cb.len()))
}
fn new_flags(b:BindNeeds)->u32 {
    b.heap() as u32 + 2*b.epochs() as u32 +4*b.srv_cache() as u32+8*b.cbv_cache() as u32
}
fn old_flags(p:&Pipe)->u32{
    let(mut l,mut z,mut v,mut c)=(false,false,false,false);
    for s in &p.stages{l|=s.ls; z|=!s.srvs.is_empty();v|=s.old_views();c|=!s.cb.is_empty()}
    (l||v) as u32+2*(l||z||v||c) as u32+4*z as u32+8*(c||z) as u32
}
// A batch is work on immutable bind metadata for 6000 draws. This deliberately
// does NOT simulate the rest of a CPU frame, any driver call, or GPU work.
#[inline(never)]
fn batch<const PREP:bool>(db:&[Pipe],trace:&[(usize,u32)],miss:usize)->u64{
    let mut sum=0u64;
    for (i,&(id,seq)) in trace.iter().enumerate(){
        let p=&db[id];
        sum=sum.wrapping_add(if PREP {new_flags(p.bits)}else{old_flags(p)} as u64);
        for s in &p.stages {
            let views=if PREP{s.prepared.needs.views()}else{s.old_views()};sum+=views as u64;
            if miss==usize::MAX || i % miss !=0 {continue}
            let snap=if PREP{s.prepared.cache_slots().and_then(|q|new_snap(q,seq))}
                     else if old_eligible(s){old_snap(s,seq)}else{None};
            if let Some((a,n))=snap{
                for v in &a[..n] {sum=sum.wrapping_add(v.addr ^ u64::from(v.version))}
            }
        }
    }
    sum
}
fn trace()->Vec<(usize,u32)>{let mut seed=0x10203040506; let mut id=0;
    (0..6000).map(|i|{if i%5==0 {id=rng(&mut seed) as usize%256;}
        (id,rng(&mut seed) as u32)}).collect()}
fn pct(values:&[u64],p:usize)->u64{values[(p*values.len()).div_ceil(100)-1]}
fn sample(label:&str,rounds:usize,f:impl Fn(bool)->u64,out:&mut String){
    assert_eq!(f(false),f(true),"{label} parity");
    for _ in 0..5{black_box(f(false));black_box(f(true));}
    let mut vals=[Vec::new(),Vec::new()];
    for i in 0..rounds{
        for k in 0..2{
            let b=(i+k)%2!=0;
            let t=Instant::now();let chk=black_box(f(b));
            let ns=t.elapsed().as_nanos() as u64;
            vals[b as usize].push(ns);writeln!(out,"{label},{i},{b},{ns},{chk}").unwrap();
        }
    }
    for v in &mut vals{v.sort_unstable();}
    println!("{label}: before p50/p95/p99 {:.3}/{:.3}/{:.3} ms; after {:.3}/{:.3}/{:.3} ms ({} pairs)",
        pct(&vals[0],50) as f64/1e6,pct(&vals[0],95) as f64/1e6,pct(&vals[0],99) as f64/1e6,
        pct(&vals[1],50) as f64/1e6,pct(&vals[1],95) as f64/1e6,pct(&vals[1],99) as f64/1e6,rounds);
}
fn main(){
    let shaders=corpus();let db=layouts();let trace=trace();let mut out="workload,pair,candidate,ns,checksum\n".to_owned();
    let b=shaders.iter().map(Vec::len).sum::<usize>();
    println!("CPU-only synthetic workload; shader batch {} buffers / {b} bytes. No game or GPU.",shaders.len());
    let sp=|new:bool|black_box(shaders.as_slice()).iter().enumerate().fold(0,|v,(i,s)|{
        let got=if new{ambient_roles::role(black_box(s))}else{legacy_role(black_box(s))};
        v+(i as u64+1)*(got.map_or(0,|x| (x as u64)+1))
    });
    sample("shader_roles",100,sp,&mut out);
    for (name,ratio) in [("bind_6000_hit_only",usize::MAX),("bind_6000_25pct_miss",4),("bind_6000_all_miss",1)]{
        sample(name,400,|b|if b{batch::<true>(black_box(&db),black_box(&trace),black_box(ratio))}
                            else{batch::<false>(black_box(&db),black_box(&trace),black_box(ratio))},&mut out);
    }
    if let Some(path)=std::env::args_os().nth(1){std::fs::write(path,out).unwrap();}
}

#[cfg(test)]
mod parity {
    use super::*;
    #[test] fn bind_results_preserve_dynamic_data_including_failures() {
        let db=layouts(); let tr=trace();
        for p in &db {
            assert_eq!(old_flags(p),new_flags(p.bits));
            for s in &p.stages {for seq in 0..255{
                let expect=if old_eligible(s){old_snap(s,seq)}else{None};
                let got=s.prepared.cache_slots().and_then(|l|new_snap(l,seq));
                assert_eq!(expect,got);
            }}
        }
        for n in [1,2,3,4,23,usize::MAX]{assert_eq!(batch::<true>(&db,&tr,n),batch::<false>(&db,&tr,n));}
    }
    #[test] fn role_matches_original_for_mixed_and_malformed_binary_input() {
        for s in corpus(){assert_eq!(legacy_role(&s),ambient_roles::role(&s));}
        let samples:[&[u8];8]=[b"CS_RayMiss_0123abCD_",b"CS_RayMiss_xyz1abcd_",b"\0",
            b"CS_CacheScreenSpaceRadiance",b"CS_ScreenProbes_TemporalResolve",b"CS_",b"CS_CS_",b"\xff\x00"];
        for a in samples{for b in samples {for c in samples{let s=[a,b,c].concat();
            for n in 0..=s.len(){assert_eq!(legacy_role(&s[..n]),ambient_roles::role(&s[..n]));}
        }}}
    }
}


#[cfg(test)]
mod av_allocations {
    use super::dsp_blocks::Inputs;

    #[test]
    fn repeated_two_job_bursts_compare_scratch_growth_at_submit() {
        const BLOCK: usize = 1024;
        const BURSTS: usize = 64;
        // The old DSP cached only the first completed input. A fresh Vec
        // with capacity < BLOCK necessarily grows when this block is copied.
        let mut old: Option<Vec<f32>> = None;
        let mut new = Inputs::new(BLOCK);
        let mut grows = [0, 0];
        let pcm = [0.25f32; BLOCK];
        for _ in 0..BURSTS {
            let mut old_jobs = [old.take().unwrap_or_default(), old.take().unwrap_or_default()];
            let mut new_jobs = [new.take(), new.take()];
            for (path, jobs) in [&mut old_jobs, &mut new_jobs].into_iter().enumerate() {
                for block in jobs {
                    block.clear();
                    grows[path] += usize::from(block.capacity() < BLOCK);
                    block.extend_from_slice(&pcm);
                    assert_eq!(block.as_slice(), &pcm);
                }
            }
            for complete in old_jobs {
                if old.is_none() { old = Some(complete); }
            }
            for complete in new_jobs { new.give_back(Some(complete)); }
        }
        assert_eq!(grows, [BURSTS+1, 0]);
        println!("synthetic DSP: {BURSTS} two-job bursts, 1024 samples; input Vec growths on submit: baseline={}, candidate={}. Two buffers reserved at activation.",grows[0],grows[1]);
    }
}
