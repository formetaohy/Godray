<p align="center">
  <img src="assets/logo.svg" alt="Lampas" width="160" />
</p>

<h1 align="center">Lampas</h1>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT licensed" /></a>
  <a href="https://github.com/formetaohy/Lampas/releases"><img src="https://img.shields.io/github/v/release/formetaohy/Lampas?label=version" alt="Version" /></a>
  <a href="https://github.com/formetaohy/Lampas/actions"><img src="https://github.com/formetaohy/Lampas/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI" /></a>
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
irm https://formetaohy.github.io/Lampas/install.ps1 | iex
```

### macOS / Linux

```sh
curl -fsSL https://formetaohy.github.io/Lampas/install.sh | sh
```

Verify and initialize:

```sh
lampas help
lampas init
```

## License

MIT
