//! GPU usage for the statistics panel.
//!
//! - NVIDIA: NVML (`libnvidia-ml.so.1`, shipped with the driver), loaded on demand.
//!   Gives the load of the whole GPU, that of *our* process (compute + video
//!   decoder) and the video memory.
//! - AMD: `gpu_busy_percent` in sysfs (overall load only).

use std::ffi::c_void;

use libloading::{Library, Symbol};

type Device = *mut c_void;

#[repr(C)]
#[derive(Default)]
struct Utilization {
    gpu: u32,
    memory: u32,
}

#[repr(C)]
#[derive(Default)]
struct Memory {
    total: u64,
    free: u64,
    used: u64,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
#[allow(dead_code)] // fields imposed by NVML's C struct
struct ProcessSample {
    pid: u32,
    timestamp: u64,
    sm: u32,
    mem: u32,
    enc: u32,
    dec: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct ProcessInfo {
    pid: u32,
    used_memory: u64,
    gpu_instance: u32,
    compute_instance: u32,
}

const NVML_SUCCESS: i32 = 0;
const NVML_ERROR_INSUFFICIENT_SIZE: i32 = 7;
/// Value returned when a process's memory is not known.
const NVML_VALUE_NOT_AVAILABLE: u64 = u64::MAX;

#[derive(Default, Clone, Copy)]
pub struct GpuUsage {
    /// Load of the whole GPU (all programs), in %.
    pub total: u32,
    /// Share of our process (compute units), in %.
    pub process: Option<u32>,
    /// Load of the hardware video decoder (NVDEC), in %. The driver does not report it per process.
    pub decoder: Option<u32>,
    /// Video memory: used by our process, used overall, total (bytes).
    pub process_vram: Option<u64>,
    pub vram: Option<(u64, u64)>,
}

enum Source {
    Nvml { lib: Library, dev: Device, last_ts: u64 },
    Sysfs(std::path::PathBuf),
}

pub struct Gpu {
    src: Source,
}

// NVML can be called from any thread, and its device handles belong to none.
unsafe impl Send for Gpu {}

/// NVIDIA's library, shipped with the driver.
#[cfg(not(windows))]
unsafe fn load_nvml() -> Option<Library> {
    unsafe { Library::new("libnvidia-ml.so.1") }.ok()
}

/// NVIDIA's library, which the driver installs in System32. It is only looked for there: a
/// `nvml.dll` left in the program's folder or in the current one must not be run.
#[cfg(windows)]
unsafe fn load_nvml() -> Option<Library> {
    use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library as WindowsLibrary};
    unsafe { WindowsLibrary::load_with_flags("nvml.dll", LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok().map(Into::into)
}

impl Gpu {
    pub fn open() -> Option<Self> {
        Self::open_nvml().or_else(Self::open_sysfs)
    }

    fn open_nvml() -> Option<Self> {
        unsafe {
            let lib = load_nvml()?;
            let init: Symbol<extern "C" fn() -> i32> = lib.get(b"nvmlInit_v2").ok()?;
            if init() != NVML_SUCCESS {
                return None;
            }
            let by_index: Symbol<extern "C" fn(u32, *mut Device) -> i32> =
                lib.get(b"nvmlDeviceGetHandleByIndex_v2").ok()?;
            let mut dev: Device = std::ptr::null_mut();
            if by_index(0, &mut dev) != NVML_SUCCESS {
                return None;
            }
            Some(Self { src: Source::Nvml { lib, dev, last_ts: 0 } })
        }
    }

    fn open_sysfs() -> Option<Self> {
        let dir = std::fs::read_dir("/sys/class/drm").ok()?;
        dir.flatten()
            .map(|e| e.path().join("device/gpu_busy_percent"))
            .find(|p| p.exists())
            .map(|p| Self { src: Source::Sysfs(p) })
    }

    pub fn sample(&mut self) -> GpuUsage {
        match &mut self.src {
            Source::Sysfs(p) => GpuUsage {
                total: std::fs::read_to_string(p).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0),
                ..Default::default()
            },
            Source::Nvml { lib, dev, last_ts } => unsafe { nvml_sample(lib, *dev, last_ts) }.unwrap_or_default(),
        }
    }
}

unsafe fn nvml_sample(lib: &Library, dev: Device, last_ts: &mut u64) -> Option<GpuUsage> {
    let mut out = GpuUsage::default();
    let pid = std::process::id();
    unsafe {
        let util: Symbol<extern "C" fn(Device, *mut Utilization) -> i32> =
            lib.get(b"nvmlDeviceGetUtilizationRates").ok()?;
        let mut u = Utilization::default();
        if util(dev, &mut u) == NVML_SUCCESS {
            out.total = u.gpu;
        }

        let mem: Symbol<extern "C" fn(Device, *mut Memory) -> i32> = lib.get(b"nvmlDeviceGetMemoryInfo").ok()?;
        let mut m = Memory::default();
        if mem(dev, &mut m) == NVML_SUCCESS {
            out.vram = Some((m.used, m.total));
        }

        // Per-process load: NVML keeps a history of samples; we read those that
        // appeared since the last read and average ours.
        if let Ok(proc_util) = lib
            .get::<extern "C" fn(Device, *mut ProcessSample, *mut u32, u64) -> i32>(b"nvmlDeviceGetProcessUtilization")
        {
            let mut n = 0u32;
            let r = proc_util(dev, std::ptr::null_mut(), &mut n, *last_ts);
            if (r == NVML_ERROR_INSUFFICIENT_SIZE || r == NVML_SUCCESS) && n > 0 {
                let mut buf = vec![ProcessSample::default(); n as usize + 8];
                n = buf.len() as u32;
                if proc_util(dev, buf.as_mut_ptr(), &mut n, *last_ts) == NVML_SUCCESS {
                    let samples = &buf[..n as usize];
                    if let Some(ts) = samples.iter().map(|s| s.timestamp).max() {
                        *last_ts = ts;
                    }
                    let ours: Vec<_> = samples.iter().filter(|s| s.pid == pid).collect();
                    if !ours.is_empty() {
                        let avg =
                            |f: fn(&ProcessSample) -> u32| ours.iter().map(|s| f(s)).sum::<u32>() / ours.len() as u32;
                        out.process = Some(avg(|s| s.sm));
                    } else {
                        out.process = Some(0);
                    }
                }
            } else {
                out.process = Some(0);
            }
        }

        if let Ok(dec) = lib.get::<extern "C" fn(Device, *mut u32, *mut u32) -> i32>(b"nvmlDeviceGetDecoderUtilization")
        {
            let (mut u, mut period) = (0u32, 0u32);
            if dec(dev, &mut u, &mut period) == NVML_SUCCESS {
                out.decoder = Some(u);
            }
        }

        // Video memory of our process (OpenGL/Vulkan context = "graphics").
        if let Ok(procs) = lib.get::<extern "C" fn(Device, *mut u32, *mut ProcessInfo) -> i32>(
            b"nvmlDeviceGetGraphicsRunningProcesses_v3",
        ) {
            let mut buf = [ProcessInfo::default(); 64];
            let mut n = buf.len() as u32;
            if procs(dev, &mut n, buf.as_mut_ptr()) == NVML_SUCCESS {
                let used: u64 = buf[..n as usize]
                    .iter()
                    .filter(|p| p.pid == pid && p.used_memory != NVML_VALUE_NOT_AVAILABLE)
                    .map(|p| p.used_memory)
                    .sum();
                if used > 0 {
                    out.process_vram = Some(used);
                }
            }
        }
    }
    Some(out)
}
