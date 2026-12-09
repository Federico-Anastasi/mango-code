use super::engine_devices::{self, parse};
use super::graphics::{adapter, nvml_outcome, Graphics, NvidiaCard, PciId, PcieLink};
use super::memory::modules;
use super::processor::{assemble, plain_cpu_name, CacheInfo, CacheKind, CoreInfo, Features, Processor, Signature};
use super::system::{has_battery_from, on_ac_from, plan_of, PowerPlan};
use super::wmi::ModuleRow;
use super::*;
use crate::hardware::{choose_build, Hardware, Vendor};
use mango_common::Build;
use nvml_wrapper::error::NvmlError;
use serde_json::Value;
use std::time::Duration;

pub(crate) fn nvidia_card(name: &str, memory_mib: u64, cc: (u32, u32), cuda: (u32, u32)) -> NvidiaCard {
    NvidiaCard {
        name: Sourced::declared(name.into()),
        pci_id: Sourced::read(PciId { vendor: 0x10DE, device: 0x2486 }),
        memory_mib: Sourced::declared(memory_mib),
        compute_capability: Sourced::declared(cc),
        cuda_driver: Sourced::declared(cuda),
        driver_version: Some(Sourced::declared("560.94".into())),
        pcie: Some(Sourced::declared(PcieLink { generation: 4, lanes: 16 })),
    }
}

pub(crate) fn graphics(adapters: Vec<super::Adapter>, nvidia: Vec<NvidiaCard>) -> Graphics {
    Graphics { adapters, nvidia, nvml_error: None }
}

const FEATURES: Features = Features { avx2: true, fma: true, avx512f: false, avx512_vnni: false, avx512_bf16: false, avx_vnni: false };
const SIGNATURE: Signature = Signature { family: 6, model: 151, stepping: 2 };

/// `performance` cores of two threads and `efficiency` of one; with no efficiency cores they are all alike.
pub(crate) fn processor(performance: u32, efficiency: u32) -> Processor {
    let class = if efficiency == 0 { 0 } else { 1 };
    let cores: Vec<CoreInfo> = (0..performance)
        .map(|_| CoreInfo { efficiency_class: class, threads: 2 })
        .chain((0..efficiency).map(|_| CoreInfo { efficiency_class: 0, threads: 1 }))
        .collect();
    assemble("Fake CPU", "GenuineIntel", SIGNATURE, FEATURES, &cores, &[], None).unwrap()
}

fn cores(class: u8, count: usize, threads: u32) -> Vec<CoreInfo> {
    vec![CoreInfo { efficiency_class: class, threads }; count]
}

fn the_memory() -> Memory {
    Memory {
        total_mib: Sourced::read(32_000),
        modules: Modules::Listed(Sourced::declared(modules(&[ModuleRow {
            capacity_bytes: Some(16 << 30),
            speed_mts: Some(5600),
            configured_speed_mts: Some(5600),
            smbios_type: Some(34),
            form_factor: Some(8),
        }]))),
    }
}

fn the_system() -> System {
    System {
        windows: Sourced::read(system::WindowsVersion { major: 10, minor: 0, build: 26200, revision: Some(1), release: Some("25H2".into()) }),
        power_plan: Some(Sourced::inferred(PowerPlan::Balanced)),
        has_battery: Some(Sourced::read(false)),
        on_ac_power: Some(Sourced::read(true)),
        npus: Sourced::read(vec!["Intel(R) AI Boost".into()]),
    }
}

/// A PC with one card, listed by Windows and by NVML, and an engine that lists it.
pub(crate) fn an_inspection() -> Inspection {
    Inspection {
        version: VERSION,
        graphics: graphics(
            vec![adapter("NVIDIA GeForce RTX 3060 Ti", 0x10DE, 0x2486, 8_023, 0, 0x11920)],
            vec![nvidia_card("NVIDIA GeForce RTX 3060 Ti", 8_192, (8, 6), (12, 6))],
        ),
        processor: processor(6, 8),
        memory: the_memory(),
        system: the_system(),
        engine_devices: Some(Sourced::declared(EngineDevices::Listed(parse("Available devices:\n  CUDA0: NVIDIA GeForce RTX 3060 Ti (8191 MiB, 7000 MiB free)\n").unwrap()))),
    }
}

/// The plans read the same hardware the description holds, for the computers the app meets.
#[test]
fn the_plans_read_what_the_description_holds() {
    let hardware = |nvidia: Vec<NvidiaCard>, adapters: Vec<super::Adapter>, ram| Hardware::from_parts(&graphics(adapters, nvidia), &processor(8, 0), ram);

    let one = hardware(
        vec![nvidia_card("NVIDIA GeForce RTX 3060 Ti", 8_192, (8, 6), (12, 6))],
        vec![adapter("NVIDIA GeForce RTX 3060 Ti", 0x10DE, 0x2486, 8_023, 0, 0x100)],
        32_768,
    );
    assert_eq!(one.gpus.iter().map(|g| (g.index, g.name.as_str(), g.memory_mib, g.cc, g.cuda_driver)).collect::<Vec<_>>(), [(0, "NVIDIA GeForce RTX 3060 Ti", 8_192, Some((8, 6)), Some((12, 6)))]);
    assert_eq!(choose_build(&one), Build::Cuda12);

    // Three cards of three makes and the processor's graphics: NVML's card first, then Windows' others in its order.
    let mixed = hardware(
        vec![nvidia_card("NVIDIA GeForce RTX 3060 Ti", 8_192, (8, 6), (12, 6))],
        vec![
            adapter("Intel(R) UHD Graphics 770", 0x8086, 0x4680, 128, 16_000, 0x300),
            adapter("NVIDIA GeForce RTX 3060 Ti", 0x10DE, 0x2486, 8_023, 0, 0x100),
            adapter("AMD Radeon RX 7800 XT", 0x1002, 0x747E, 16_368, 0, 0x200),
        ],
        65_536,
    );
    assert_eq!(mixed.gpus.iter().map(|g| (g.index, g.name.as_str(), g.vendor)).collect::<Vec<_>>(), [
        (0, "NVIDIA GeForce RTX 3060 Ti", Vendor::Nvidia),
        (1, "Intel(R) UHD Graphics 770", Vendor::Intel),
        (2, "AMD Radeon RX 7800 XT", Vendor::Amd),
    ]);
    assert_eq!(mixed.usable().map(|g| g.index).collect::<Vec<_>>(), [0, 2], "the integrated graphics does not count beside cards that do");
    assert_eq!(choose_build(&mixed), Build::Cuda12);

    // Only the integrated graphics of a laptop with an AMD processor: it borrows the PC's memory when the user lets it.
    let mut laptop = hardware(vec![], vec![adapter("AMD Radeon(TM) Graphics", 0x1002, 0x1638, 512, 7_700, 0x200)], 15_700);
    assert_eq!((laptop.gpus[0].memory_mib, laptop.gpus[0].shared_mib), (512, 7_700));
    assert_eq!((laptop.usable().count(), choose_build(&laptop)), (0, Build::Cpu));
    laptop.integrated = true;
    assert_eq!((laptop.usable().count(), choose_build(&laptop)), (1, Build::Vulkan));

    let none = hardware(vec![], vec![], 16_384);
    assert!(none.gpus.is_empty());
    assert_eq!(choose_build(&none), Build::Cpu);
}

/// NVML that answers badly is told from NVML that is not there: only the first keeps its reason.
#[test]
fn an_nvidia_driver_that_does_not_answer_is_told_from_one_that_is_not_there() {
    let card = || vec![(nvidia_card("NVIDIA GeForce RTX 3060 Ti", 8_192, (8, 6), (12, 6)), 700)];
    assert_eq!(nvml_outcome(Ok(card())).0.len(), 1);
    assert_eq!(nvml_outcome(Err(NvmlError::DriverNotLoaded)), (vec![], None));
    assert_eq!(nvml_outcome(Err(NvmlError::LibraryNotFound)), (vec![], None));
    let (cards, reason) = nvml_outcome(Err(NvmlError::NotSupported));
    assert!(cards.is_empty() && reason.is_some());
}

#[test]
fn the_processor_has_its_performance_and_efficiency_cores() {
    // A Core Ultra 5 245K: 6 performance and 8 efficiency cores, one thread each.
    let arrow = cores_of(&[(1, 6, 1), (0, 8, 1)]);
    let p = assemble("Intel Core Ultra 5 245K", "GenuineIntel", SIGNATURE, FEATURES, &arrow, &[], Some(4200)).unwrap();
    assert_eq!((p.physical_cores.value, p.logical_processors.value), (14, 14));
    assert_eq!((p.performance_cores.value, p.efficiency_cores.value), (6, 8));
    assert_eq!(p.performance_cores.source, Source::Inferred);
    assert_eq!(p.physical_cores.source, Source::Read);
    assert_eq!(p.core_classes.value.iter().map(|c| (c.efficiency_class, c.cores, c.threads)).collect::<Vec<_>>(), [(0, 8, 8), (1, 6, 6)]);
    assert_eq!(p.base_mhz, Some(Sourced::declared(4200)));
    // The plans count every physical core, as they always did.
    assert_eq!(Hardware::from_parts(&graphics(vec![], vec![]), &p, 32_768).cpu.cores, 14);

    // An i7-12700K: 8 performance cores of two threads, 4 efficiency cores of one.
    let alder: Vec<CoreInfo> = cores_of(&[(1, 8, 2), (0, 4, 1)]);
    let p = assemble("12th Gen Intel Core i7-12700K", "GenuineIntel", SIGNATURE, FEATURES, &alder, &[], None).unwrap();
    assert_eq!((p.physical_cores.value, p.logical_processors.value, p.performance_cores.value, p.efficiency_cores.value), (12, 20, 8, 4));

    // Three classes (low-power, efficiency, performance): everything under the top one is efficiency.
    let three = cores_of(&[(0, 2, 1), (1, 8, 1), (2, 6, 2)]);
    let p = assemble("Intel Core Ultra 7 155H", "GenuineIntel", SIGNATURE, FEATURES, &three, &[], None).unwrap();
    assert_eq!((p.performance_cores.value, p.efficiency_cores.value, p.core_classes.value.len()), (6, 10, 3));

    // Cores that are all alike: all performance, no efficiency.
    let ryzen = cores(0, 8, 2);
    let p = assemble("AMD Ryzen 7 5825U", "AuthenticAMD", SIGNATURE, FEATURES, &ryzen, &[], None).unwrap();
    assert_eq!((p.performance_cores.value, p.efficiency_cores.value, p.logical_processors.value), (8, 0, 16));

    assert!(assemble("x", "x", SIGNATURE, FEATURES, &[], &[], None).is_err(), "no core listed is not a processor");
}

fn cores_of(groups: &[(u8, usize, u32)]) -> Vec<CoreInfo> {
    groups.iter().flat_map(|&(class, count, threads)| cores(class, count, threads)).collect()
}

#[test]
fn the_caches_are_counted_by_level_and_kind() {
    let cache = |level, kind, kib: u32| CacheInfo { level, kind, size_bytes: kib * 1024 };
    let mut listed = Vec::new();
    for _ in 0..6 {
        listed.extend([cache(1, CacheKind::Data, 48), cache(1, CacheKind::Instruction, 32), cache(2, CacheKind::Unified, 2048)]);
    }
    listed.push(cache(3, CacheKind::Unified, 24_576));
    let p = assemble("x", "x", SIGNATURE, FEATURES, &cores(0, 6, 1), &listed, None).unwrap();
    assert_eq!(
        p.caches.value.iter().map(|c| (c.level, c.kind, c.size_kib, c.count)).collect::<Vec<_>>(),
        [(1, CacheKind::Instruction, 32, 6), (1, CacheKind::Data, 48, 6), (2, CacheKind::Unified, 2048, 6), (3, CacheKind::Unified, 24_576, 1)]
    );
}

/// Real brand strings of Intel and AMD processors, as the CPU gives them.
#[test]
fn the_processor_is_named_as_a_person_writes_it() {
    for (brand, name) in [
        ("Intel(R) Core(TM) i7-10700K CPU @ 3.80GHz", "Intel Core i7-10700K"),
        ("Intel(R) Core(TM) i5-8250U CPU @ 1.60GHz  ", "Intel Core i5-8250U"),
        ("12th Gen Intel(R) Core(TM) i7-12700K", "12th Gen Intel Core i7-12700K"),
        ("Intel(R) Core(TM) Ultra 7 155H", "Intel Core Ultra 7 155H"),
        ("Intel(R) Xeon(R) CPU E5-2680 v4 @ 2.40GHz", "Intel Xeon E5-2680 v4"),
        ("AMD Ryzen 7 5825U with Radeon Graphics         ", "AMD Ryzen 7 5825U"),
        ("AMD Ryzen 5 2500U with Radeon Vega Mobile Gfx  ", "AMD Ryzen 5 2500U"),
        ("AMD Ryzen 9 5900X 12-Core Processor            ", "AMD Ryzen 9 5900X"),
        ("AMD Ryzen Threadripper 3970X 32-Core Processor", "AMD Ryzen Threadripper 3970X"),
        ("AMD Ryzen 7 7800X3D 8-Core Processor", "AMD Ryzen 7 7800X3D"),
        ("AMD Athlon(tm) II X2 250 Processor", "AMD Athlon II X2 250 Processor"),
    ] {
        assert_eq!(plain_cpu_name(brand), name, "{brand}");
    }
}

#[test]
fn the_memory_modules_are_told_from_what_the_firmware_declares() {
    let row = |gib: Option<u64>, speed, configured, smbios_type, form_factor| ModuleRow {
        capacity_bytes: gib.map(|g| g << 30),
        speed_mts: speed,
        configured_speed_mts: configured,
        smbios_type,
        form_factor,
    };
    let listed = modules(&[
        row(Some(16), Some(3200), Some(2666), Some(26), Some(8)),
        row(Some(8), Some(3200), Some(0), Some(26), Some(12)),
        row(Some(16), Some(7500), Some(7500), Some(35), Some(21)),
        row(None, None, None, None, None),
    ]);
    assert_eq!(listed.iter().map(|m| (m.capacity_mib, m.kind, m.form, m.speed_mts, m.configured_speed_mts)).collect::<Vec<_>>(), [
        (Some(16_384), MemoryKind::Ddr4, MemoryForm::Dimm, Some(3200), Some(2666)),
        (Some(8_192), MemoryKind::Ddr4, MemoryForm::SoDimm, Some(3200), None),
        (Some(16_384), MemoryKind::Lpddr5, MemoryForm::Soldered, Some(7500), Some(7500)),
        (None, MemoryKind::Unknown, MemoryForm::Unknown, None, None),
    ]);
}

#[test]
fn the_power_status_and_plans_are_read_as_windows_numbers_them() {
    assert_eq!(plan_of(0x381b4222_f694_41f0_9685_ff5bb260df2e), PowerPlan::Balanced);
    assert_eq!(plan_of(0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c), PowerPlan::HighPerformance);
    assert_eq!(plan_of(0xa1841308_3541_4fab_bc81_f71556f20b4a), PowerPlan::PowerSaver);
    assert_eq!(plan_of(0xe9a42b02_d5df_448d_aa00_03f14749eb61), PowerPlan::UltimatePerformance);
    assert_eq!(plan_of(0x1234), PowerPlan::Custom);
    assert_eq!((has_battery_from(128), has_battery_from(1), has_battery_from(255)), (Some(false), Some(true), None));
    assert_eq!((on_ac_from(0), on_ac_from(1), on_ac_from(255)), (Some(false), Some(true), None));
}

#[test]
fn the_engine_devices_are_read_from_what_it_prints() {
    let devices = parse(
        "ggml_vulkan: Found 2 Vulkan devices:\nAvailable devices:\r\n  Vulkan0: AMD Radeon(TM) Graphics (8176 MiB, 8000 MiB free)\r\n  CUDA1: NVIDIA GeForce RTX 3060 Ti (8191 MiB, 7000 MiB free)\r\n\r\n",
    )
    .unwrap();
    assert_eq!(
        devices.iter().map(|d| (d.backend.as_str(), d.index, d.name.as_str(), d.total_mib, d.free_mib)).collect::<Vec<_>>(),
        [("Vulkan", 0, "AMD Radeon(TM) Graphics", 8176, 8000), ("CUDA", 1, "NVIDIA GeForce RTX 3060 Ti", 8191, 7000)]
    );
    assert_eq!(parse("Available devices:\r\n  (none)\r\n"), Some(vec![]), "an engine that sees no card says so");
    assert_eq!(parse("usage: llama-server [options]"), None);
    assert_eq!(parse("Available devices:\r\n  Vulkan0: AMD Radeon(TM) Graphics (8176 MiB)\r\n"), None, "a line of another shape is not a list without that card");
}

/// An engine of ours as a script: `--list-devices` runs `body`.
fn engine_script(body: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("server.cmd");
    std::fs::write(&program, format!("@echo off\r\nif \"%1\"==\"--list-devices\" goto list\r\nexit /b 2\r\n:list\r\n{body}\r\n")).unwrap();
    (dir, program)
}

#[test]
fn an_engine_is_asked_for_its_devices_and_not_waited_for_forever() {
    let limit = Duration::from_secs(10);
    let (_dir, listing) = engine_script("echo Available devices:\r\necho   Vulkan0: AMD Radeon RX 7800 XT (16368 MiB, 15000 MiB free)\r\nexit /b 0");
    let answer = engine_devices::ask(&listing, limit);
    assert_eq!(answer.source, Source::Declared);
    assert!(matches!(&answer.value, EngineDevices::Listed(d) if d.len() == 1 && d[0].free_mib == 15_000), "{answer:?}");

    let (_dir, none) = engine_script("echo Available devices:\r\necho   (none)\r\nexit /b 0");
    assert_eq!(engine_devices::ask(&none, limit).value, EngineDevices::Listed(vec![]));

    let (_dir, failing) = engine_script("echo the driver is too old for this build\r\nexit /b 3");
    assert_eq!(engine_devices::ask(&failing, limit).value, EngineDevices::Unavailable(Unavailable::Failed { code: Some(3) }));

    let (_dir, babble) = engine_script("echo hello\r\nexit /b 0");
    assert_eq!(engine_devices::ask(&babble, limit).value, EngineDevices::Unavailable(Unavailable::Unreadable));

    assert_eq!(engine_devices::ask(&listing.with_file_name("gone.exe"), limit).value, EngineDevices::Unavailable(Unavailable::NotInstalled));

    // A driver that never answers: the engine is stopped when the limit is over and the description goes on.
    let (_dir, silent) = engine_script(":spin\r\ngoto spin");
    let started = std::time::Instant::now();
    let answer = engine_devices::ask(&silent, Duration::from_millis(400));
    assert_eq!(answer.value, EngineDevices::Unavailable(Unavailable::TimedOut));
    assert_eq!(answer.source, Source::Read);
    assert!(started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed());
}

/// Every value of the description says where it comes from: a leaf is either inside a `{value, source}` pair or one of
/// the few plain fields listed here.
#[test]
fn every_value_says_where_it_comes_from() {
    fn walk(node: &Value, path: &str, in_pair: bool, plain: &mut Vec<String>) {
        match node {
            Value::Object(map) if map.len() == 2 && map.contains_key("value") && map.contains_key("source") => {
                assert!(["read", "inferred", "declared"].contains(&map["source"].as_str().unwrap()), "{path}");
                walk(&map["value"], &format!("{path}.value"), true, plain);
            }
            Value::Object(map) => map.iter().for_each(|(k, v)| walk(v, &format!("{path}.{k}"), in_pair, plain)),
            Value::Array(items) => items.iter().enumerate().for_each(|(i, v)| walk(v, &format!("{path}[{i}]"), in_pair, plain)),
            Value::Null => {}
            _ if !in_pair => plain.push(path.to_string()),
            _ => {}
        }
    }
    let mut inspection = an_inspection();
    inspection.graphics.nvml_error = Some("a driver that lacks functions".into());
    let mut plain = Vec::new();
    walk(&serde_json::to_value(&inspection).unwrap(), "", false, &mut plain);
    assert_eq!(plain, [".version", ".graphics.nvml_error"]);
}

/// The description carries nothing that tells whose computer it is: no name of the person or of the PC, no path, no
/// serial number, and not the LUID Windows gives the adapters at each boot.
#[test]
fn the_description_has_no_identifiers() {
    let mut inspection = an_inspection();
    inspection.graphics.adapters[0].luid = 0xDEAD_BEEF_1234;
    let text = serde_json::to_string(&inspection).unwrap();
    for variable in ["USERNAME", "COMPUTERNAME", "USERDOMAIN"] {
        if let Some(value) = std::env::var_os(variable).map(|v| v.to_string_lossy().into_owned()).filter(|v| v.len() > 2) {
            assert!(!text.to_lowercase().contains(&value.to_lowercase()), "{variable}");
        }
    }
    assert!(!text.contains('\\') && !text.contains(":/") && !text.to_lowercase().contains("luid") && !text.contains("244837814047284"), "{text}");
}

#[test]
fn the_description_is_versioned_and_survives_being_written() {
    let inspection = an_inspection();
    let text = serde_json::to_string(&inspection).unwrap();
    assert!(text.starts_with(&format!("{{\"version\":{VERSION},")), "the version comes first");
    let mut back: Inspection = serde_json::from_str(&text).unwrap();
    back.graphics.adapters[0].luid = inspection.graphics.adapters[0].luid;
    assert_eq!(back, inspection);
}

/// A reading of this computer, to see that the structure fills: Windows, DXGI, NVML, the topology and WMI answer here.
/// Not run with the others: it is a reading of the machine the tests run on.
#[test]
#[ignore = "reads this computer's graphics adapters and the management service"]
fn this_computer_is_described() {
    let started = std::time::Instant::now();
    let inspection = read(None).unwrap();
    println!("{} ms\n{}", started.elapsed().as_millis(), serde_json::to_string_pretty(&inspection).unwrap());
    assert_eq!(inspection.version, VERSION);
    assert!(inspection.processor.physical_cores.value >= 1 && !inspection.processor.name.value.is_empty());
    assert!(inspection.processor.logical_processors.value >= inspection.processor.physical_cores.value);
    assert!(inspection.memory.total_mib.value > 1024);
    assert!(inspection.system.windows.value.major >= 10 && inspection.system.windows.value.build > 0);
    let Modules::Listed(listed) = &inspection.memory.modules else { panic!("WMI gave no modules: {:?}", inspection.memory.modules) };
    assert!(!listed.value.is_empty() && listed.value.iter().all(|m| m.capacity_mib.is_some_and(|c| c > 0)));
    assert!(!inspection.processor.caches.value.is_empty() && inspection.system.power_plan.is_some());
    let hardware = Hardware::from(&inspection);
    assert_eq!(hardware.cpu.cores, inspection.processor.physical_cores.value);
    assert_eq!(hardware.gpus.len(), inspection.graphics.nvidia.len() + inspection.graphics.adapters.iter().filter(|a| a.vendor.value != Vendor::Nvidia || inspection.graphics.nvidia.is_empty()).count());
}
