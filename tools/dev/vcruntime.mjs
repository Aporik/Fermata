// The Microsoft Visual C++ runtime DLLs that llama.cpp and ONNX Runtime import, deployed app-local
// beside Fermata.exe so that a PC without the Visual C++ Redistributable still runs them.
//
// The package is the x64 CRT redist payload of Visual Studio 2026's default MSVC toolset, from the
// channel manifest at https://aka.ms/vs/18/stable/channel. The runtime must be at least as new as
// the newest toolset that linked any importer: ggml-vulkan.dll of llama.cpp b13368 says 14.52.
// Never pin a Preview toolset, whose files Microsoft does not license for redistribution.
export const vcRuntimeVersion = "14.52.37029";
const folder = "Contents/VC/Redist/MSVC/14.52.37025/x64/Microsoft.VC145.CRT";
const vcRuntimeHashes = {
  // llama.cpp and ONNX Runtime.
  "vcruntime140.dll": "eb1ee979bf02324712346e5bdbfc59c785388bc50d18cc2688aae4b0734915a0",
  "vcruntime140_1.dll": "a14b4a42a2c6df04d6d53a8340816023d953406f7f3d94996c7cab30c414ff63",
  "msvcp140.dll": "59d325227321d52b9a523ea401ce6787a5d59f78229a0ff3a6f124e5d3445685",
  // Only onnxruntime.dll 1.31.0, which the speech and detector packages carry.
  "msvcp140_1.dll": "1c6522f4d005539109aa040f063659704bfda94a224142f50942573cfbcf7ec9",
};
export const vcRuntime = {
  url: "https://download.visualstudio.microsoft.com/download/pr/aad09a18-fd5d-45d3-91e5-9fc87e932d9f/40d09d7e3ee369b84c7fb47cb76e773c54f2614e24d72fbcbf38a3821f67f86b/Microsoft.VC.14.52.CRT.Redist.X64.base.vsix",
  sha256: "40d09d7e3ee369b84c7fb47cb76e773c54f2614e24d72fbcbf38a3821f67f86b",
  programs: {},
  libraries: Object.keys(vcRuntimeHashes).map((name) => `${folder}/${name}`),
  hashes: Object.fromEntries(
    Object.entries(vcRuntimeHashes).map(([name, hash]) => [`${folder}/${name}`, hash]),
  ),
};
