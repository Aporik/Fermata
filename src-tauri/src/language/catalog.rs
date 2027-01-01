//! Every model Fermata downloads for llama.cpp. A new model or revision is one entry here.
use super::pc::Gpu;
use crate::asset::hub::Pin;
use fermata_core::diagnostics::MusicAsset;
use fermata_core::translation::Translator;

/// What a model is for. This PC can have several of its models and uses one of them.
pub(crate) struct Purpose {
    /// The folder of its models. Fermata owns everything in it.
    pub folder: &'static str,
    pub asset: MusicAsset,
    /// From the least to the most demanding. The first runs on any PC and is the recommended one.
    pub models: &'static [Entry],
}

pub(crate) struct Entry {
    /// Saved as the person's choice and with the vectors that it made.
    pub id: &'static str,
    /// Raise it with every new `pin`.
    pub version: u32,
    pub name: &'static str,
    pub pin: Pin,
    /// Video memory in use while it runs on Vulkan, in bytes.
    pub memory: u64,
    /// How a translation model is asked. `None` for a model of another purpose.
    pub translator: Option<Translator>,
    /// Set for a model that never runs on the CPU.
    pub gpu_only: Option<GpuOnly>,
}

pub(crate) struct GpuOnly {
    /// The device's own memory that Settings asks for, in bytes.
    pub own: u64,
    /// Free video memory for a start, in bytes.
    pub free: u64,
}

/// Decimal, since a card sold as 8 GB reports slightly less than that in GiB.
const GB: u64 = 1_000_000_000;

pub(crate) static TRANSLATION: Purpose = Purpose {
    folder: "translation",
    asset: MusicAsset::Translation,
    models: &[
        Entry {
            id: "Hy-MT3-1.8B-Q4_K_M",
            version: 1,
            name: "Hy-MT3 1.8B",
            pin: Pin {
                repository: "tencent/Hy-MT3-1.8B-GGUF",
                revision: "02969629feae5b30a9c084179517a5de188f8862",
                file: "Hy-MT3-1.8B-Q4_K_M.gguf",
                size: 1_348_432_160,
                sha256: "bae6e591103654ff43ef0de7d1492f6e6df1f955505f6bb2cc52e86fc399a942",
            },
            memory: 1_500_000_000,
            translator: Some(Translator::Small),
            gpu_only: None,
        },
        Entry {
            id: "Hy-MT3-7B-Q4_K_M",
            version: 1,
            name: "Hy-MT3 7B",
            pin: Pin {
                repository: "tencent/Hy-MT3-7B-GGUF",
                revision: "4447cb3fa166b0a9b7219fe942a7fa979ac46423",
                file: "Hy-MT3-7B-Q4_K_M.gguf",
                size: 5_145_531_232,
                sha256: "e08a5098918c6615e1a84fbe714637237bfdc832e17761bdde4bb65878eb17c9",
            },
            memory: 5_300_000_000,
            translator: Some(Translator::Large),
            gpu_only: Some(GpuOnly {
                own: 8 * GB,
                free: 6 << 30,
            }),
        },
    ],
};

/// Finds what a channel said by its meaning. Nothing downloads it unless the person asks.
pub(crate) static EMBEDDING: Purpose = Purpose {
    folder: "embedding",
    asset: MusicAsset::Embedding,
    models: &[Entry {
        id: "embeddinggemma-300M-Q8_0",
        version: 1,
        name: "EmbeddingGemma 300M",
        pin: Pin {
            repository: "ggml-org/embeddinggemma-300M-GGUF",
            revision: "0f741b5a6585bd53aeb15cd1372c56f2a0f65e12",
            file: "embeddinggemma-300M-Q8_0.gguf",
            size: 333_590_944,
            sha256: "b5ce9d77a3fc4b3b39ccb5643c36777911cc4eb46a66962eadfa3f5f60490d63",
        },
        memory: 650_000_000,
        translator: None,
        gpu_only: None,
    }],
};

impl Purpose {
    pub(crate) fn find(&self, id: &str) -> Option<&'static Entry> {
        self.models.iter().find(|entry| entry.id == id)
    }

    pub(crate) fn recommended(&self) -> &'static Entry {
        &self.models[0]
    }
}

impl Entry {
    /// The GPU's own memory that Settings asks for and `gpu` lacks, in bytes. `None` where it runs.
    pub(crate) fn lacks(&self, gpu: Gpu) -> Option<u64> {
        let needs = self.gpu_only.as_ref()?.own;
        (!matches!(gpu, Gpu::Vulkan { own } if own >= needs)).then_some(needs)
    }

    /// The folder's name under the purpose's.
    pub(crate) fn folder(&self) -> String {
        format!("{}-{}", self.id, self.version)
    }
}

impl PartialEq for Entry {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_gpu_of_8_gb_runs_the_large_translator() {
        let lacks = |gpu| {
            assert_eq!(TRANSLATION.recommended().lacks(gpu), None);
            TRANSLATION.models[1].lacks(gpu)
        };
        assert_eq!(lacks(Gpu::Vulkan { own: 8 * GB }), None);
        for gpu in [Gpu::Vulkan { own: 8 * GB - 1 }, Gpu::None, Gpu::Unknown] {
            assert_eq!(lacks(gpu), Some(8 * GB));
        }
    }

    #[test]
    fn every_pin_is_complete_and_every_folder_its_own() {
        let mut folders = std::collections::HashSet::new();
        for purpose in [&TRANSLATION, &EMBEDDING] {
            for entry in purpose.models {
                let hex = |text: &str, length| {
                    text.len() == length
                        && (text.bytes()).all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                };
                assert!(hex(entry.pin.revision, 40) && hex(entry.pin.sha256, 64));
                assert!(entry.version > 0 && entry.pin.size > 0);
                assert!(folders.insert((purpose.folder, entry.folder())));
            }
        }
    }
}
