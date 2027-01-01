# Speech model 1

Use PowerShell, uv and the repo toolchain from the checkout root. Keep all inputs, output and the raw 32-byte Ed25519 music key outside the checkout. Set `$source` to a new directory, `$runtime` to the [detector source directory](../songdb/README.md#detector), `$key` to the key file and `$out` to the build directory.

## Inputs

Use the [official INT8 export](https://huggingface.co/third-intelligence/Haas-ja-v1.5-ONNX/tree/c456bae7792f550169e40c6141ce311f112795c7/Haas-ja-v1.5-int8). The SHA-256 pins in [build.py](build.py) cover each downloaded file, including the unmodified config and Apache license. The shared [package builder](../songdb/sign.py) checks the Windows x64 ONNX Runtime 1.31.0 DLL against `0c42dc4e278f0968fdf9ebf1b1e54a74c657a9942e70803e453c91993451cf4c`. Supply its `onnxruntime-LICENSE` and `onnxruntime-ThirdPartyNotices.txt` beside it.

```powershell
$revision = "c456bae7792f550169e40c6141ce311f112795c7"
$base = "https://huggingface.co/third-intelligence/Haas-ja-v1.5-ONNX/resolve/$revision/Haas-ja-v1.5-int8"
New-Item -ItemType Directory -Path $source
foreach ($file in "encoder.onnx", "encoder_weights.bin", "decoder_step.onnx", "decoder_joint.onnx", "tokenizer.json", "vocab.json", "mel_filterbank.f32", "mel_window.f32", "config.json") {
    curl.exe -fL "$base/$file" -o "$source/$file"
    if ($LASTEXITCODE) { throw "Failed to download $file" }
}
curl.exe -fL https://www.apache.org/licenses/LICENSE-2.0.txt -o "$source/Haas-LICENSE"
uv run tools/speech/build.py --source $source --runtime $runtime --output $out --key $key
```

## Verify before publication

The output directory `speech-1` contains `speech.json` and `speech-1.bin.zst`. Schema 1 signs the UTF-8 payload with the [music envelope](../songdb/README.md). The manifest names the payload in `name` and the speech model in `model` (`Haas-ja-v1.5`). Each member, the concatenation and the zstd frame have a size and SHA-256. The member order is the DLL, the nine model files in download order, `Haas-LICENSE`, `Haas-NOTICE.txt`, then the two runtime notices in the order above. The config adds `language` (`ja`) and `timestamp_lag` (0.24 seconds). Use the offline encoder and the ONNX decoder backend.

The ignored tests check the signature and hashes of the unpacked members, then compare synthetic speech, music and silence against [Haas-ASR](https://github.com/third-intelligence/Haas-ASR/tree/b4c7a4febb51c91ca8ec9d11e1851ae61022866c/ondevice/onnx) with the offline ONNX decoder in verbatim mode. Each WAV has a little-endian float32 log-mel matrix in band order and JSON with token IDs, frame times in milliseconds before lag correction, and text. Set `FERMATA_SPEECH_PACKAGE` to a directory with the members under their names and `speech.json`.

```powershell
uv run --no-project --with cryptography==51.0.1 --with zstandard==0.26.0 python -B tools/speech/test_build.py
$env:FERMATA_SPEECH_PACKAGE = $unpacked
node tools/dev/run.mjs core nextest run --locked -p fermata-core --run-ignored only log_mel_matches
node tools/dev/run.mjs cargo nextest run --locked -p fermata --run-ignored only synthetic_sound
```

The other ignored tests in [goldens.rs](../../src-tauri/src/speech/goldens.rs) compare the recognizer with the official runner on private sets, and the worker with itself from several starts. They outlast the limit of `nextest`, so run them with `cargo test`. Their comments name the variables and the layout of the files.

```powershell
node tools/dev/run.mjs cargo test --locked -p fermata speech::goldens::log_mel -- --ignored --nocapture
node tools/dev/run.mjs cargo test --locked -p fermata speech::goldens::recognized -- --ignored --nocapture
node tools/dev/run.mjs cargo test --locked -p fermata speech::goldens::stretches -- --ignored --nocapture
node tools/dev/run.mjs cargo test --locked -p fermata speech::goldens::the_rows -- --ignored --nocapture
```

Publishing requires approval. Use the `speech-v1` prerelease, upload the immutable payload first and replace the manifest last. For a new model, update the revision, file pins and integer version in the builder before signing.
