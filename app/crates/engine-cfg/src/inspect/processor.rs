//! The processor: name and signature from the CPUID instruction, cores, their efficiency classes and the caches from
//! Windows' topology, the instruction sets the code may use.

use super::{registry, Sourced};
use anyhow::{bail, Context, Result};
use mango_common::tr;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use windows::Win32::System::SystemInformation::{
    GetLogicalProcessorInformationEx, RelationAll, RelationCache, RelationProcessorCore, SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Processor {
    /// As a person writes it, without the trademarks, the clock and the count of cores (`plain_cpu_name`).
    pub name: Sourced<String>,
    /// The maker's identifier string of the CPUID instruction (`GenuineIntel`, `AuthenticAMD`).
    pub vendor: Sourced<String>,
    pub signature: Sourced<Signature>,
    pub physical_cores: Sourced<u32>,
    /// Threads the processor runs at once: the physical cores twice where they have two threads each.
    pub logical_processors: Sourced<u32>,
    /// The cores grouped by the efficiency class Windows gives them, from the most efficient to the most powerful.
    pub core_classes: Sourced<Vec<CoreClass>>,
    /// The cores of the highest class: all of them on a processor whose cores are alike.
    pub performance_cores: Sourced<u32>,
    /// The cores of the lower classes: 0 on a processor whose cores are alike.
    pub efficiency_cores: Sourced<u32>,
    pub caches: Sourced<Vec<Cache>>,
    pub features: Sourced<Features>,
    /// The clock Windows records for the first core at start (`~MHz`).
    pub base_mhz: Option<Sourced<u32>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signature {
    pub family: u32,
    pub model: u32,
    pub stepping: u32,
}

/// Cores that Windows puts in the same efficiency class; a higher class is a more powerful core.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreClass {
    pub efficiency_class: u32,
    pub cores: u32,
    pub threads: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheKind {
    Unified,
    Instruction,
    Data,
    Trace,
}

/// The caches of one level and kind, which are `count` alike: a second-level cache of each core is one entry with the
/// number of cores as `count`, the third-level one that all the cores share has a `count` of 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cache {
    pub level: u32,
    pub kind: CacheKind,
    pub size_kib: u32,
    pub count: u32,
}

/// The instruction sets the program may use: the processor has them and the operating system saves their registers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Features {
    pub avx2: bool,
    pub fma: bool,
    pub avx512f: bool,
    pub avx512_vnni: bool,
    pub avx512_bf16: bool,
    /// The VEX-encoded VNNI of Alder Lake and later, which has no AVX-512 behind it.
    pub avx_vnni: bool,
}

/// One core as Windows lists it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CoreInfo {
    pub efficiency_class: u8,
    pub threads: u32,
}

/// One cache as Windows lists it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CacheInfo {
    pub level: u8,
    pub kind: CacheKind,
    pub size_bytes: u32,
}

pub(crate) fn read() -> Result<Processor> {
    let cpuid = raw_cpuid::CpuId::new();
    let brand = cpuid.get_processor_brand_string().with_context(|| tr!("la CPU non dice il suo nome", "the CPU doesn't say its name"))?;
    let vendor = cpuid.get_vendor_info().with_context(|| tr!("la CPU non dice chi la fa", "the CPU doesn't say who makes it"))?;
    let signature = cpuid
        .get_feature_info()
        .map(|f| Signature { family: f.family_id().into(), model: f.model_id().into(), stepping: f.stepping_id().into() })
        .with_context(|| tr!("la CPU non dice il suo modello", "the CPU doesn't say its model"))?;
    let features = Features {
        avx2: std::is_x86_feature_detected!("avx2"),
        fma: std::is_x86_feature_detected!("fma"),
        avx512f: std::is_x86_feature_detected!("avx512f"),
        avx512_vnni: std::is_x86_feature_detected!("avx512vnni"),
        avx512_bf16: std::is_x86_feature_detected!("avx512bf16"),
        avx_vnni: std::is_x86_feature_detected!("avxvnni"),
    };
    let (cores, caches) = topology()?;
    let base_mhz = registry::dword(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "~MHz");
    assemble(&plain_cpu_name(brand.as_str()), vendor.as_str(), signature, features, &cores, &caches, base_mhz)
}

/// The processor from what was read; an empty list of cores is a topology Windows did not give.
pub(crate) fn assemble(name: &str, vendor: &str, signature: Signature, features: Features, cores: &[CoreInfo], caches: &[CacheInfo], base_mhz: Option<u32>) -> Result<Processor> {
    let Some(top) = cores.iter().map(|c| c.efficiency_class).max() else {
        bail!("{}", tr!("Non riesco a contare i core della CPU.", "I can't count the CPU cores."));
    };
    let mut classes: BTreeMap<u8, CoreClass> = BTreeMap::new();
    for core in cores {
        let class = classes.entry(core.efficiency_class).or_insert(CoreClass { efficiency_class: core.efficiency_class.into(), cores: 0, threads: 0 });
        class.cores += 1;
        class.threads += core.threads;
    }
    let performance = classes[&top].cores;
    let mut grouped: BTreeMap<(u8, CacheKind, u32), u32> = BTreeMap::new();
    for cache in caches {
        *grouped.entry((cache.level, cache.kind, cache.size_bytes / 1024)).or_insert(0) += 1;
    }
    Ok(Processor {
        name: Sourced::read(name.to_string()),
        vendor: Sourced::read(vendor.to_string()),
        signature: Sourced::read(signature),
        physical_cores: Sourced::read(cores.len() as u32),
        logical_processors: Sourced::read(cores.iter().map(|c| c.threads).sum()),
        core_classes: Sourced::read(classes.into_values().collect()),
        performance_cores: Sourced::inferred(performance),
        efficiency_cores: Sourced::inferred(cores.len() as u32 - performance),
        caches: Sourced::read(grouped.into_iter().map(|((level, kind, size_kib), count)| Cache { level: level.into(), kind, size_kib, count }).collect()),
        features: Sourced::read(features),
        base_mhz: base_mhz.map(Sourced::declared),
    })
}

/// The cores and the caches as Windows lists them.
fn topology() -> Result<(Vec<CoreInfo>, Vec<CacheInfo>)> {
    // SAFETY: two calls to the same Windows function: the first says how many bytes are needed, the second fills a
    // buffer of that size. Each element declares its length (`Size`) and its kind (`Relationship`), and only the part of
    // the union that kind names is read; the group masks of a core are read up to the count the element gives.
    unsafe {
        let mut bytes = 0u32;
        let _ = GetLogicalProcessorInformationEx(RelationAll, None, &mut bytes);
        let mut buf = vec![0u8; bytes as usize];
        GetLogicalProcessorInformationEx(RelationAll, Some(buf.as_mut_ptr().cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>()), &mut bytes)
            .with_context(|| tr!("Non riesco a contare i core della CPU.", "I can't count the CPU cores."))?;
        let (mut cores, mut caches, mut pos) = (Vec::new(), Vec::new(), 0usize);
        while pos < bytes as usize {
            let e = &*buf.as_ptr().add(pos).cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>();
            if e.Relationship == RelationProcessorCore {
                let p = &e.Anonymous.Processor;
                let masks = std::slice::from_raw_parts(p.GroupMask.as_ptr(), p.GroupCount as usize);
                cores.push(CoreInfo { efficiency_class: p.EfficiencyClass, threads: masks.iter().map(|m| m.Mask.count_ones()).sum() });
            } else if e.Relationship == RelationCache {
                let c = &e.Anonymous.Cache;
                // CACHE_RELATIONSHIP.Type: 0 unified, 1 instruction, 2 data, 3 trace.
                let kind = match c.Type.0 {
                    1 => CacheKind::Instruction,
                    2 => CacheKind::Data,
                    3 => CacheKind::Trace,
                    _ => CacheKind::Unified,
                };
                caches.push(CacheInfo { level: c.Level, kind, size_bytes: c.CacheSize });
            }
            pos += e.Size as usize;
        }
        Ok((cores, caches))
    }
}

/// The processor's name as a person writes it: «Intel(R) Core(TM) i7-10700K CPU @ 3.80GHz» is «Intel Core i7-10700K»,
/// «AMD Ryzen 9 5900X 12-Core Processor» is «AMD Ryzen 9 5900X». Without the trademarks, the word «CPU», the clock after
/// «@», the graphics after «with» and the count of cores; the name is only shown, nothing is matched on it.
pub(crate) fn plain_cpu_name(brand: &str) -> String {
    let name = brand.split(" @ ").next().unwrap_or(brand);
    let name = name.split(" with ").next().unwrap_or(name);
    let words: Vec<&str> = name.split_whitespace().collect();
    let cores = |w: &str| w.strip_suffix("-Core").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    let cut = words.iter().position(|w| cores(w)).filter(|&i| words[i + 1..] == ["Processor"]).unwrap_or(words.len());
    words[..cut]
        .iter()
        .map(|w| w.replace("(R)", "").replace("(r)", "").replace("(TM)", "").replace("(tm)", ""))
        .filter(|w| !w.is_empty() && w != "CPU")
        .collect::<Vec<_>>()
        .join(" ")
}
