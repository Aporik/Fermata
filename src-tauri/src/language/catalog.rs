//! Every model Fermata downloads for llama.cpp. A new model or revision is one entry here.
use super::pc::{Gpu, Pc};
use crate::asset::hub::Pin;
use fermata_core::diagnostics::MusicAsset;
use fermata_core::summaries;
use fermata_core::translation::Translator;
use serde_json::Value;

/// What a model is for. This PC can have several of its models, and runs use one of them.
pub(crate) struct Purpose {
    /// The folder of its models. Fermata owns everything in it.
    pub folder: &'static str,
    pub asset: MusicAsset,
    /// An unfinished download continues at launch. Otherwise it waits until Settings opens or
    /// something asks for the model again.
    pub resumes: bool,
    /// What a connection check asks, with the schema of the answer or null for plain text.
    pub probe: fn() -> (String, Value),
    /// From the least to the most demanding. The first runs on any PC.
    pub models: &'static [Entry],
}

pub(crate) struct Entry {
    /// Saved in summaries as `model.id` and with the person's choice.
    pub id: &'static str,
    /// Saved in summaries as `model.version`. Raise it with every new `pin`.
    pub version: u32,
    pub name: &'static str,
    pub pin: Pin,
    /// Video memory in use while it runs on Vulkan, in bytes.
    pub memory: u64,
    /// How a translation model is asked. `None` for a model of another purpose.
    pub translator: Option<Translator>,
    /// Set for a model that never runs on the CPU.
    pub gpu_only: Option<GpuOnly>,
    pub recommend: Recommend,
}

pub(crate) struct GpuOnly {
    /// The device's own memory that Settings asks for, in bytes.
    pub own: u64,
    /// Free video memory for a start, in bytes.
    pub free: u64,
}

pub(crate) enum Recommend {
    Always,
    /// The runtime's Vulkan device has `vram` of its own, or there is none and the PC has `ram`.
    From {
        vram: u64,
        ram: u64,
    },
    Never,
}

/// Decimal, since a card or a PC sold as 8 or 16 GB reports slightly less than that in GiB.
const GB: u64 = 1_000_000_000;

pub(crate) static SUMMARY: Purpose = Purpose {
    folder: "summary",
    asset: MusicAsset::Summary,
    resumes: true,
    probe: summaries::probe,
    models: &[
        Entry {
            id: "gemma-4-E2B-it-qat-q4_0",
            version: 1,
            name: "Gemma 4 E2B",
            pin: Pin {
                repository: "google/gemma-4-E2B-it-qat-q4_0-gguf",
                revision: "675cff42a74c774d6cb76f76d8eacb49b48c9b93",
                file: "gemma-4-E2B_q4_0-it.gguf",
                size: 3_349_516_256,
                sha256: "fa401b55b07ee70a54c6dae3903c783a6e65064312529ea57175cb5f8dec6634",
            },
            memory: 3_300_000_000,
            translator: None,
            gpu_only: None,
            recommend: Recommend::Always,
        },
        Entry {
            id: "gemma-4-E4B-it-qat-q4_0",
            version: 1,
            name: "Gemma 4 E4B",
            pin: Pin {
                repository: "google/gemma-4-E4B-it-qat-q4_0-gguf",
                revision: "4b4a2c1d584be7264f87aac328a1bc739ce81b6c",
                file: "gemma-4-E4B_q4_0-it.gguf",
                size: 5_154_941_280,
                sha256: "676c35070db6dbe52f93e9c864ee0fba4eddea94b9c875d9cb10daff453fbaee",
            },
            memory: 5_300_000_000,
            translator: None,
            gpu_only: None,
            recommend: Recommend::From {
                vram: 8 * GB,
                ram: 16 * GB,
            },
        },
        Entry {
            id: "gemma-4-12B-it-qat-q4_0",
            version: 1,
            name: "Gemma 4 12B",
            pin: Pin {
                repository: "google/gemma-4-12B-it-qat-q4_0-gguf",
                revision: "29d097773436b69ff9feafd636ab4cf873786537",
                file: "gemma-4-12b-it-qat-q4_0.gguf",
                size: 6_975_879_296,
                sha256: "93567e57a8fe10b23569b9d9ec38cd005deedf71e29477c421a4b83f418a538b",
            },
            memory: 9_000_000_000,
            translator: None,
            gpu_only: None,
            recommend: Recommend::Never,
        },
    ],
};

pub(crate) static TRANSLATION: Purpose = Purpose {
    folder: "translation",
    asset: MusicAsset::Translation,
    resumes: false,
    probe: || {
        (
            "Translate into Korean. Answer with the translation alone.\n\nこんにちは".into(),
            Value::Null,
        )
    },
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
            recommend: Recommend::Always,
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
            recommend: Recommend::Never,
        },
    ],
};

/// Finds what a channel said by its meaning. Nothing downloads it unless the person asks.
pub(crate) static EMBEDDING: Purpose = Purpose {
    folder: "embedding",
    asset: MusicAsset::Embedding,
    resumes: false,
    probe: || (String::new(), Value::Null),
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
        recommend: Recommend::Always,
    }],
};

impl Purpose {
    pub(crate) fn find(&self, id: &str) -> Option<&'static Entry> {
        self.models.iter().find(|entry| entry.id == id)
    }

    /// The recommended model where no PC changes it, which spares the device list.
    pub(crate) fn everywhere(&self) -> Option<&'static Entry> {
        let depends = |entry: &Entry| matches!(entry.recommend, Recommend::From { .. });
        if self.models.iter().any(depends) {
            return None;
        }
        self.models
            .iter()
            .find(|entry| matches!(entry.recommend, Recommend::Always))
    }

    /// The most demanding model that suits `pc`.
    pub(crate) fn recommended(&self, pc: &Pc) -> &'static Entry {
        let suits = |entry: &&Entry| match entry.recommend {
            Recommend::Always => true,
            Recommend::From { vram, ram } => match pc.gpu {
                Gpu::Vulkan { own } => own >= vram,
                // The runtime runs on the CPU in both cases.
                Gpu::None | Gpu::Unknown => pc.ram >= ram,
            },
            Recommend::Never => false,
        };
        let models = self.models;
        models.iter().rfind(suits).unwrap_or(&models[0])
    }
}

impl Entry {
    /// The GPU's own memory that Settings asks for and `pc` lacks, in bytes. `None` where it runs.
    pub(crate) fn lacks(&self, pc: &Pc) -> Option<u64> {
        let needs = self.gpu_only.as_ref()?.own;
        (!matches!(pc.gpu, Gpu::Vulkan { own } if own >= needs)).then_some(needs)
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

    fn recommended(gpu: Gpu, ram: u64) -> &'static str {
        SUMMARY.recommended(&Pc { gpu, ram }).name
    }

    #[test]
    fn each_side_of_the_bounds_gets_its_model() {
        let vulkan = |own| Gpu::Vulkan { own };
        // Memory of its own decides, whatever the PC has.
        assert_eq!(recommended(vulkan(8 * GB), 0), "Gemma 4 E4B");
        assert_eq!(recommended(vulkan(8 * GB - 1), 64 * GB), "Gemma 4 E2B");
        // An integrated GPU shares the PC's memory and owns little.
        assert_eq!(recommended(vulkan(128 << 20), 64 * GB), "Gemma 4 E2B");
        assert_eq!(recommended(vulkan(96 * GB), 128 * GB), "Gemma 4 E4B");
        // The CPU runs it without Vulkan and after a failed device list.
        for gpu in [Gpu::None, Gpu::Unknown] {
            assert_eq!(recommended(gpu, 16 * GB), "Gemma 4 E4B");
            assert_eq!(recommended(gpu, 16 * GB - 1), "Gemma 4 E2B");
        }
        let pc = Pc {
            gpu: Gpu::None,
            ram: 0,
        };
        assert_eq!(TRANSLATION.recommended(&pc).name, "Hy-MT3 1.8B");
    }

    #[test]
    fn only_a_gpu_of_8_gb_runs_the_large_translator() {
        let lacks = |gpu| {
            let pc = Pc { gpu, ram: 64 * GB };
            assert_eq!(TRANSLATION.models[0].lacks(&pc), None);
            assert_eq!(TRANSLATION.recommended(&pc).name, "Hy-MT3 1.8B");
            TRANSLATION.models[1].lacks(&pc)
        };
        assert_eq!(lacks(Gpu::Vulkan { own: 8 * GB }), None);
        for gpu in [Gpu::Vulkan { own: 8 * GB - 1 }, Gpu::None, Gpu::Unknown] {
            assert_eq!(lacks(gpu), Some(8 * GB));
        }
    }

    #[test]
    fn every_pin_is_complete_and_every_folder_its_own() {
        let mut folders = std::collections::HashSet::new();
        for purpose in [&SUMMARY, &TRANSLATION, &EMBEDDING] {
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
