# Third-party notices

Fermata ships the following third-party components. The installer places each full license text under `licenses/`.

| Component                                                                                                                                    | License                                                                             | Text                                                                                       |
| -------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| Fermata Sans, derived from Geist, Pretendard, and Source fonts                                                                               | SIL Open Font License 1.1                                                           | `licenses/Fermata-Sans-OFL.txt`                                                            |
| Remix Icon                                                                                                                                   | Remix Icon License v1.0                                                             | `licenses/Remix-Icon-License.txt`                                                          |
| yt-dlp 2026.12.12 (`yt-dlp.exe`)                                                                                                             | Unlicense. The executable bundles GPL-2.0-or-later mutagen, so it is GPL as a whole | `licenses/yt-dlp-Unlicense.txt`, `licenses/yt-dlp-third-party.txt`, `licenses/GPL-3.0.txt` |
| Deno 2.9.9 (`deno.exe`)                                                                                                                      | MIT                                                                                 | `licenses/Deno-MIT.txt`                                                                    |
| FFmpeg n8.1.3-1018-g945159fc5b, shared LGPL build by BtbN (`ffmpeg.exe`, `ffprobe.exe`, and the `av*.dll` and `sw*.dll` libraries they load) | LGPL-3.0-or-later                                                                   | `licenses/FFmpeg-LGPL-3.0.txt`, `licenses/GPL-3.0.txt`                                     |

yt-dlp, Deno, `ffmpeg`, and `ffprobe` are unmodified upstream programs that Fermata runs as separate processes. `ffmpeg` and `ffprobe` load the unmodified FFmpeg DLLs installed beside them. Their source code is available here:

- yt-dlp: https://github.com/yt-dlp/yt-dlp/tree/2026.12.12. `licenses/yt-dlp-third-party.txt` lists the bundled components and how to request their source.
- Deno: https://github.com/denoland/deno/tree/v2.9.9.
- FFmpeg: https://github.com/FFmpeg/FFmpeg/commit/945159fc5b, built by the scripts at https://github.com/BtbN/FFmpeg-Builds with the `win64-lgpl-shared-8.1` target of release `autobuild-2026-11-30-12-45`.
