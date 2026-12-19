# Monthly song database

Run from the checkout root with the repo toolchain, uv, 7-Zip (`7z`) and tar. Reserve 30 GB beside the output, plus space for release history. The builder downloads the [latest MusicBrainz full export](https://data.metabrainz.org/pub/musicbrainz/data/fullexport/), checks SHA256SUMS and reads only the [CC0 core dump](https://musicbrainz.org/doc/MusicBrainz_Database/Download). For an offline build add `--dump <folder>` containing `mbdump.tar.bz2` and its `SHA256SUMS`.

Keep all inputs and outputs outside the repository. Use one recording UUID per line for the fixed selection, a raw 32-byte Ed25519 private key matching the app pin and a directory of **all previously published** SQLite files (empty before the first release). Retain the SQLite file after each publication. Each current MusicBrainz GID redirect names the final entity by numeric ID, including merges across skipped releases. Only targets still in the catalog resolve.

```powershell
uv run tools/songdb/build.py --stats $stats --key $key --history $shipped --output $out
```

A rebuild of the same dump needs the next two-digit revision, e.g. `--revision 2`. Never reuse a published version. Review the reported counts and sizes before publishing. The manifest signs the UTF-8 bytes of the inner JSON string `payload` exactly as decoded. The outer `signature` is standard Base64.

## Publish separately

Set `$version` to the reported version. For the first publication only, run the following after the app change lands.

```powershell
$dir = Join-Path $out $version
$file = Join-Path $dir "songdb-$version.sqlite"
gh release create music-v1 "$file.zst" "$dir/songdb.json" --repo Aporik/Fermata --target main --prerelease --latest=false --title "Music assets v1" --notes "Signed Fermata music assets. Song data from MusicBrainz (CC0)."
if ($LASTEXITCODE -eq 0) { Copy-Item -LiteralPath $file -Destination $shipped }
```

For later publications set `$dir` and `$file` as above. Upload the immutable payload first. Replace the manifest last.

```powershell
gh release upload music-v1 "$file.zst" --repo Aporik/Fermata
if ($LASTEXITCODE -ne 0) { throw "Payload upload failed" }
gh release upload music-v1 "$dir/songdb.json" --repo Aporik/Fermata --clobber
if ($LASTEXITCODE -eq 0) { Copy-Item -LiteralPath $file -Destination $shipped }
```

## Consumers

The builder's [keys.rs](keys.rs) and matching share `key` and `live_base` in [`fermata_core::music`](../../crates/fermata-core/src/music/mod.rs). Query `title_key` by exact key or a prefix range. Basis 0 means a recording name or alias, 1 a shortened title and 2 a Work name or alias. Check `artist_key` against the recording credits or Work writers. Recording lengths are milliseconds. UUID blobs use network byte order. For recording MBID lookup use `WHERE substr(mbid,1,2) = substr(?1,1,2) AND mbid = ?1`. Read the active version once per connection and open its file read-only.

## Detector

Use the same signing key and release as the catalog. Keep inputs and output outside this checkout. Set `$source` to the directory containing the five supplied files and `$version` to 2 for CED-Mini with b-mini2. Increase it for every new package. Schema 1 uses the pinned Windows x64 ONNX Runtime 1.31.0. Changing the runtime requires a new app build because the first loaded DLL remains mapped until exit.

```powershell
uv run tools/songdb/detector.py --source $source --output $out --version $version --key $key
```

The builder adds [the CED-Mini notice](CED-Mini-NOTICE.txt). The signed manifest lists the size and SHA-256 of each member, the concatenation and its zstd frame. The order is `onnxruntime.dll`, `ced-mini-encoder.onnx`, `b-mini2.onnx`, `onnxruntime-LICENSE`, `onnxruntime-ThirdPartyNotices.txt`, `CED-Mini-NOTICE.txt`. Check the models before publication.

```powershell
$env:FERMATA_DETECTOR_MODELS = $source
node tools/dev/run.mjs cargo nextest run --locked -p fermata --no-capture music::model
```

Once approved, publish to the existing prerelease in this order.

```powershell
$dir = Join-Path $out "detector-$version"
gh release upload music-v1 "$dir/detector-$version.bin.zst" --repo Aporik/Fermata
if ($LASTEXITCODE -ne 0) { throw "Payload upload failed" }
gh release upload music-v1 "$dir/detector.json" --repo Aporik/Fermata --clobber
```

## Offline fixtures

Run these before publishing. CI covers the Rust tests. The Python builder checks run locally.

```powershell
uv run --no-project --with duckdb==2.0.1 --with cryptography==51.0.1 --with zstandard==0.26.0 python -B tools/songdb/test_build.py
node tools/dev/run.mjs core nextest run --locked -p fermata-core music::
node tools/dev/run.mjs cargo test --locked -p fermata music::
```
