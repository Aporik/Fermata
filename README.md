# Fermata

Fermata is a Windows desktop app in early development. It will save YouTube channels and local recordings to a portable folder that stays readable without the app. The [feature map](docs/roadmap.md) lists planned releases.

## Development

Install [mise](https://mise.jdx.dev), [rustup](https://rustup.rs), MSVC Build Tools with the Windows SDK, and WebView2. Then run:

```sh
mise trust
mise install
mise run setup
mise run dev
```

`mise tasks ls` lists the other commands.
