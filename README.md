<p align="center">
  <img src="assets/logo.svg" alt="Godray" width="256" />
</p>

<h1 align="center">Godray</h1>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT licensed" /></a>
  <a href="https://crates.io/crates/godray"><img src="https://img.shields.io/crates/v/godray?label=version" alt="Version" /></a>
  <a href="https://github.com/formetaohy/Godray/actions"><img src="https://github.com/formetaohy/Godray/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI" /></a>
</p>

Frame-capture graphics debugging for AI agents: capture a frame, inspect it, and replay it — all from the command line.

## Features

- Vulkan, D3D12, D3D11 and Metal
- Concise, token-efficient output
- Low-overhead frame capture
- Full frame inspection
- Resource export
- Faithful replay
- Capture diffing

## Install

### Windows

```powershell
irm https://formetaohy.github.io/Godray/install.ps1 | iex
```

### macOS / Linux

```sh
curl -fsSL https://formetaohy.github.io/Godray/install.sh | sh
```

Verify and initialize:

```sh
godray help
godray init
```

## License

MIT
