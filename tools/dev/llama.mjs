// The official Windows Vulkan archive includes tools Fermata never runs.
// Keep every CPU variant so ggml can select one on the user's processor.
export const llamaTag = "b13368";
export const llamaHashes = {
  "llama-server.exe": "489ac235aecb3e3778bc2d42dec27d9eb06079cffbd9471a3d20dc97dd68fae2",
  "llama-server-impl.dll": "31923b72b5b436294df62dc2804ece4bbffc30228166bc0cad6b9e3f63b6703c",
  "llama-common.dll": "953a9c36db72f4edc162a728ef9cb9b02da7d85bbb0d1b0eaeb031a552361ebb",
  "llama.dll": "626c7a7d36af55e49eafafa7027006d3acce3514330be559d9c49376d7251d8e",
  "mtmd.dll": "987ae9aba8773228d4c0043a60f0ffff833693fc9e2c0fd6268f4f2058119ca2",
  "libomp.dll": "1e4222f195d84e7355109d778e751dfe3c085e42c947f7fe3d7853181329dd40",
  "ggml.dll": "7e929a23a5c800668d81862aad853286cf23c828651bf8adfef38567c85fd3d7",
  "ggml-base.dll": "71ece3f497486a5cd3c08893039b0ae44a8eae3833c157b7ef55e475ba3892c1",
  "ggml-vulkan.dll": "9eed4cc83f20c1d04f8085b8a2fb0aa6f33ab3eec24de43b8a4f1efbacbdc3fd",
  "ggml-cpu-alderlake.dll": "3bcf7f7d7f01101e189cbb5758fc33ac9e0f3241d6f9134c1ee792b47077cf90",
  "ggml-cpu-cannonlake.dll": "f9fb5c4033e0655cf11586cba2d3d0100592260e96fcb7351b20ac14fa837537",
  "ggml-cpu-cascadelake.dll": "cbf18d2dd1f2a394c1351ae9ecaeb2b0ccf62592c7120d94b697acd9104b5c64",
  "ggml-cpu-cooperlake.dll": "f8e5d7440010aa6ebe6d0d0fcee4e3c0b53d6c395ce1c6c25227fff769a893fd",
  "ggml-cpu-haswell.dll": "f172cffa8600ade4d46d8c0ea403c5f3159b48d589202cfb058a6befd2355c77",
  "ggml-cpu-icelake.dll": "cdad66b5ed5ad8ad16e63f5a77eda192029dac2b1e9808e0810aba174531aadb",
  "ggml-cpu-ivybridge.dll": "2192762a2ddf644c67635d2916422be1488a19d84e6de20bc9b142e59d3aeb90",
  "ggml-cpu-piledriver.dll": "10c72c810179201b4a6f801a37593f724580f833cde7be6c827bd50df1edb479",
  "ggml-cpu-sandybridge.dll": "7fd77da17d81509ede9978177f95d8590e3157bb9d2fb00ae7f71b38a3614ec0",
  "ggml-cpu-sapphirerapids.dll": "0c736ece3cd7d1c9b53d41a0caa2d8beee5d6ab927582585e3439f1a5caa6c3c",
  "ggml-cpu-skylakex.dll": "d71160cdb034b017c238b352cbbbbe6750d7a9358245183e608ff55df2c843e5",
  "ggml-cpu-sse42.dll": "4b80a936290ef3a493569c122ae7b0751cb56fd721640c9d70592a9f83a771d8",
  "ggml-cpu-x64.dll": "d23cd00a3fe8eed14f99b91a73187f2d1e900d0ddfb8673780159d14e223d416",
  "ggml-cpu-zen4.dll": "e72f464e72aa0f2ceb876bbc33efab741e7de67a62c02fb94160cac5653f5eaf",
  "LICENSE-LLVM-OpenMP": "fdad1758a9e1f9d5a81e18879b3406772115edc92c24bfa36b70c654f325e8e4",
};
export const llama = {
  url: `https://github.com/ggml-org/llama.cpp/releases/download/${llamaTag}/llama-${llamaTag}-bin-win-vulkan-x64.zip`,
  sha256: "77549767d85ad0fa04d8c5823394baad7b24ee032e2f444b065c65d51e125a07",
  programs: { "llama-server": "llama-server.exe" },
  libraries: Object.keys(llamaHashes).filter((name) => name.endsWith(".dll")),
  notices: ["LICENSE-LLVM-OpenMP"],
  hashes: llamaHashes,
};
