//! The GPU that this PC offers a model.
use super::Runtime;
use fermata_core::import::Cancel;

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

impl Gpu {
    pub(crate) fn read(runtime: Option<&Runtime>) -> Self {
        match runtime.map(|runtime| runtime.vulkan(&Cancel::default())) {
            Some(Ok(Some(card))) => Self::Vulkan {
                own: dedicated(&card.name),
            },
            Some(Ok(None)) => Self::None,
            Some(Err(_)) | None => Self::Unknown,
        }
    }
}

/// llama.cpp also counts shared memory for an integrated GPU, so ask Windows about the adapter
/// of the same name. Without one, 0.
#[cfg(windows)]
pub(super) fn dedicated(name: &str) -> u64 {
    adapter(name).map_or(0, |found| found.DedicatedVideoMemory as u64)
}

/// The adapter of that name with the most memory of its own.
#[cfg(windows)]
fn adapter(name: &str) -> Option<windows::Win32::Graphics::Dxgi::DXGI_ADAPTER_DESC1> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
    // SAFETY: every call only reads, on interfaces that live until the end of the function.
    let factory = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }.ok()?;
    (0..)
        .map_while(|index| unsafe { factory.EnumAdapters1(index) }.ok())
        .filter_map(|adapter| unsafe { adapter.GetDesc1() }.ok())
        .filter(|found| {
            let text = String::from_utf16_lossy(&found.Description);
            text.trim_end_matches('\0').trim() == name
        })
        .max_by_key(|found| found.DedicatedVideoMemory)
}

/// Dedicated video memory that all processes use on the adapter of that name, in bytes, as Task
/// Manager shows it.
#[cfg(windows)]
pub(super) fn in_use(name: &str) -> Option<u64> {
    use windows::Win32::System::Performance::{
        PDH_FMT_COUNTERVALUE, PDH_FMT_LARGE, PDH_HCOUNTER, PDH_HQUERY, PdhAddEnglishCounterW,
        PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterValue, PdhOpenQueryW,
    };
    use windows::core::HSTRING;
    let id = adapter(name)?.AdapterLuid;
    let path = format!(
        "\\GPU Adapter Memory(luid_0x{:08X}_0x{:08X}_phys_0)\\Dedicated Usage",
        id.HighPart, id.LowPart
    );
    let mut query = PDH_HQUERY::default();
    let mut counter = PDH_HCOUNTER::default();
    let mut value = PDH_FMT_COUNTERVALUE::default();
    // SAFETY: every pointer is to a local that outlives its call, and the query closes last. A
    // large format fills `largeValue`.
    unsafe {
        if PdhOpenQueryW(None, 0, &mut query) != 0 {
            return None;
        }
        let read = PdhAddEnglishCounterW(query, &HSTRING::from(path), 0, &mut counter) == 0
            && PdhCollectQueryData(query) == 0
            && PdhGetFormattedCounterValue(counter, PDH_FMT_LARGE, None, &mut value) == 0;
        PdhCloseQuery(query);
        read.then(|| u64::try_from(value.Anonymous.largeValue).ok())?
    }
}

#[cfg(not(windows))]
pub(super) fn dedicated(_: &str) -> u64 {
    0
}

#[cfg(not(windows))]
pub(super) fn in_use(_: &str) -> Option<u64> {
    None
}
