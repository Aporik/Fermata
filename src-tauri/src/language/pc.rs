//! What this PC offers a model.
use super::Runtime;
use fermata_core::import::Cancel;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pc {
    pub gpu: Gpu,
    /// Memory that Windows can use, in bytes.
    pub ram: u64,
}

/// The device the runtime uses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Gpu {
    Vulkan {
        /// Dedicated video memory in bytes, without what it shares with the PC.
        own: u64,
    },
    None,
    /// The device list failed, so the next run tries the CPU.
    Unknown,
}

impl Pc {
    pub(crate) fn read(runtime: Option<&Runtime>) -> Self {
        let gpu = match runtime.map(|runtime| runtime.vulkan(&Cancel::default())) {
            Some(Ok(Some(name))) => Gpu::Vulkan {
                own: dedicated(&name),
            },
            Some(Ok(None)) => Gpu::None,
            Some(Err(_)) | None => Gpu::Unknown,
        };
        Self { gpu, ram: ram() }
    }
}

/// llama.cpp also counts shared memory for an integrated GPU, so ask Windows about the adapter
/// of the same name. Without one, 0.
#[cfg(windows)]
fn dedicated(name: &str) -> u64 {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
    // SAFETY: every call only reads, on interfaces that live until the end of the function.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return 0;
    };
    (0..)
        .map_while(|index| unsafe { factory.EnumAdapters1(index) }.ok())
        .filter_map(|adapter| unsafe { adapter.GetDesc1() }.ok())
        .filter(|found| {
            let text = String::from_utf16_lossy(&found.Description);
            text.trim_end_matches('\0').trim() == name
        })
        .map(|found| found.DedicatedVideoMemory as u64)
        .max()
        .unwrap_or(0)
}

#[cfg(windows)]
fn ram() -> u64 {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: the struct lives through the call and holds its own size.
    match unsafe { GlobalMemoryStatusEx(&mut status) } {
        Ok(()) => status.ullTotalPhys,
        Err(_) => 0,
    }
}

#[cfg(not(windows))]
fn dedicated(_: &str) -> u64 {
    0
}

#[cfg(not(windows))]
fn ram() -> u64 {
    0
}
