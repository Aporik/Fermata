# Summary model 1

Use PowerShell, uv and the repo toolchain from the checkout root. Keep the inputs, the output and the raw 32-byte Ed25519 music key outside the checkout. Set `$source` to a new directory, `$key` to the key file and `$out` to a new build directory. Reserve about 7 GB.

## Inputs

Use the official GGUF in [google/gemma-4-E2B-it-qat-q4_0-gguf](https://huggingface.co/google/gemma-4-E2B-it-qat-q4_0-gguf/tree/675cff42a74c774d6cb76f76d8eacb49b48c9b93). The repository is not gated. Its model card and [license page](https://ai.google.dev/gemma/docs/gemma_4_license) state Apache-2.0 without added use terms, and it ships no NOTICE file. The SHA-256 pins in [build.py](build.py) cover the GGUF and the Apache license text.

```powershell
$revision = "675cff42a74c774d6cb76f76d8eacb49b48c9b93"
New-Item -ItemType Directory -Path $source
curl.exe -fL "https://huggingface.co/google/gemma-4-E2B-it-qat-q4_0-gguf/resolve/$revision/gemma-4-E2B_q4_0-it.gguf" -o "$source/gemma-4-E2B_q4_0-it.gguf"
if ($LASTEXITCODE) { throw "Failed to download the model" }
curl.exe -fL https://www.apache.org/licenses/LICENSE-2.0.txt -o "$source/Gemma-LICENSE"
uv run tools/summary/build.py --source $source --output $out --key $key
```

## Verify before publication

The output directory `summary-1` contains `summary.json` and `summary-1.gguf.part-1` through `part-4`. The builder writes `NOTICE.txt` with the source and revision. It joins the unmodified GGUF as `model.gguf`, then `LICENSE` and `NOTICE.txt`, and splits the result into 1 GiB parts. Schema 1 signs the UTF-8 payload with the [music envelope](../songdb/README.md). The manifest holds `kind` (`summary`), `schema`, the integer `version`, `model` (`gemma-4-E2B-it-qat-q4_0`), the ordered `parts` and the three `files`, each with size and SHA-256. The `model.gguf` hash equals the upstream pin.

The Rust test installs the local release into a disposable directory and runs one short generation through the bundled llama.cpp runtime.

```powershell
uv run --no-project --with cryptography==51.0.1 --with zstandard==0.26.0 python -B tools/summary/test_build.py
$env:FERMATA_SUMMARY_PACKAGE = Join-Path $out "summary-1"
node tools/dev/run.mjs cargo nextest run --locked -p fermata --no-capture language::package::
```

## Publish separately

Publishing requires approval. For the first publication, create the prerelease with the parts, then add the manifest.

```powershell
$dir = Join-Path $out "summary-1"
$parts = Get-ChildItem $dir -Filter "summary-1.gguf.part-*" | Sort-Object { [int]($_.Name -replace '.*-', '') }
gh release create summary-v1 $parts.FullName --repo Aporik/Fermata --target main --prerelease --latest=false --title "Summary model v1" --notes "Signed Fermata summary model. Gemma 4 E2B QAT Q4_0 GGUF by Google DeepMind (Apache-2.0)."
if ($LASTEXITCODE -ne 0) { throw "Part upload failed" }
gh release upload summary-v1 "$dir/summary.json" --repo Aporik/Fermata
```

For a later version, raise `VERSION` and update the revision and pins in the builder before signing. Never reuse a published version or part name. Upload the new parts first and replace the manifest last with `gh release upload summary-v1 "$dir/summary.json" --repo Aporik/Fermata --clobber`.
