<div align="center">

# TensorPortal

**Native Local LLM Gateway & Multi-Endpoint AI Desktop Workbench**

[English](README.md) | [简体中文](README.zh-CN.md)

[![Version](https://img.shields.io/badge/version-v0.1.0-FF5A1F?style=flat-square)](https://github.com/wuliRothschild/TensorPortal/releases/tag/v0.1.0)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue?style=flat-square)](LICENSE)
[![Stack](https://img.shields.io/badge/Tauri%202-Rust%20%2B%20Vue%203-24C8DB?style=flat-square)](https://tauri.app)

</div>

---

## Overview

**TensorPortal** is a self-contained desktop workbench for running, hot-swapping, monitoring, and testing local AI inference backends through a single unified HTTP endpoint (`http://127.0.0.1:8848` by default).

Powered by **Tauri 2**, an embedded **Rust (`axum`) native gateway**, and a **Vue 3 + TypeScript** frontend, TensorPortal spawns inference servers on demand, manages exclusive GPU residency groups, automatically unloads idle models via TTL, streams multi-channel logs, and exposes both **OpenAI-compatible** and **Anthropic Messages** APIs with zero external proxy binaries required.

## Key Features

- **Embedded Native Rust Gateway (`axum`)**
  - Unified local API routing: `/v1/chat/completions`, `/v1/completions`, `/v1/responses`, `/v1/embeddings`, `/v1/messages`, `/v1/messages/count_tokens`, `/v1/audio/{transcriptions,translations,speech}`, `/v1/images/generations`, `/v1/videos/generations`, and `/upstream/{model}/*`.
  - On-demand child process launching with macro expansion (`${PORT}`, custom YAML `macros`), alias mapping, `stripParams` / `setParams`, and external-port proxy entries.
  - Exclusive GPU groups (`swap` / `exclusive` / `persistent`), configurable idle TTL unloading, and clean **Win32 Job Object** process-tree supervision on Windows so no orphaned backend processes linger after exit.
- **Visual YAML & Engine Configuration**
  - Comment- and macro-preserving `gateway.yaml` editing powered by `eemeli/yaml` Document AST.
  - Built-in JSON config tree editor, structured CLI flag editor, and automatic `--help` CLI flag introspection for registered engines.
- **Engine Hub & Capability Probing**
  - Register managed executables (`llama.cpp`, `NInfer`, `Strata`, `PolyStrata`, custom binaries/scripts) or external HTTP/WebSocket ports (e.g., `vLLM`, `ComfyUI`, `audio.cpp`).
  - Verify individual modalities (`text`, `vision`, `translate`, `embedding`, `asr`, `asr-stream`, `tts`, `image`, `video`) with live endpoint probes.
- **Hardware Telemetry, Logs & Playground**
  - Real-time GPU / VRAM / power / temperature / CPU / RAM monitoring with throughput history (prefill & decode `tok/s`).
  - Three-channel SSE log viewer (`proxy`, `upstream`, `gateway`) with filtering and performance line highlighting.
  - Built-in interactive Playground for testing local models directly.
- **System Tray, Autostart & 8 Appearance Themes**
  - Single-instance desktop app with tri-state system tray icon (`active` / `idle` / `offline`), close-to-tray, and Windows Task Scheduler logon autostart helper (`scripts/toggle-autostart.ps1`).
  - 8 curated themes — **Craft** (`Swiss Optical`, `Liquid Mercury`, `Studio Console`, `Ceramic Arch`) and **Classic** (`Obsidian`, `Liquid Glass`, `Aurora`, `Daylight`) — with customizable accent color, surface material, wallpaper backdrop, motion level, and density.

## Architecture

```text
+-------------------------------------------------------------------+
|               TensorPortal Desktop (Tauri 2 + Vue 3)              |
|  Models · Engine Hub · Visual YAML Editor · Monitor · Logs · Chat |
+-------------------------------+-----------------------------------+
                                | Tauri IPC + HTTP/SSE
                                v
+-------------------------------------------------------------------+
|                Embedded Native Rust Gateway (axum)                |
|  OpenAI /v1/*  ·  Anthropic /v1/messages  ·  /api/* Telemetry     |
|  Process Supervisor (TTL · Exclusive Groups · Win32 Job Objects)  |
+-------------------+---------------------------+-------------------+
                    | Managed child processes   | HTTP proxy
                    v                           v
      llama.cpp / NInfer / Strata / ...     vLLM / ComfyUI / ...
```

## Quick Start

### Option 1: Prebuilt Binary (Windows x64)

1. Download `TensorPortal-v0.1.0-windows-x64.exe` from the [Releases](https://github.com/wuliRothschild/TensorPortal/releases/tag/v0.1.0) page.
2. Place it in a dedicated directory alongside `engines.yaml` (from [`engines.example.yaml`](engines.example.yaml)) and `gateway.yaml` (from [`gateway.example.yaml`](gateway.example.yaml)).
3. Launch the executable. Point any OpenAI- or Anthropic-compatible client to `http://127.0.0.1:8848` (API key can be any non-empty placeholder).

### Option 2: Build from Source

**Prerequisites**: Node.js `>= 20`, `pnpm`, Rust stable toolchain, and [Tauri 2 system prerequisites](https://v2.tauri.app/start/prerequisites/).

```bash
git clone https://github.com/wuliRothschild/TensorPortal.git
cd TensorPortal
cp engines.example.yaml engines.yaml   # declare your local or external engines
cp gateway.example.yaml gateway.yaml   # edit paths to your local engines & weights
pnpm install

# Development (desktop app with hot reload)
pnpm tauri dev

# Frontend-only browser preview (mock telemetry & sample models)
pnpm dev

# Production release build (embeds frontend dist/ via Tauri custom-protocol)
pnpm tauri build --no-bundle
```

## Configuration

- `tensorportal.config.json`: default gateway `configPath` (`gateway.yaml`) and `listenAddr` (`127.0.0.1:8848`).
- `engines.yaml`: declarative zero-hardcoding engine registry (`discovery` rules, `configStyle`, `cmdTemplate`, `capabilities`). Editable via YAML or the Extensions UI without recompiling. See [`engines.example.yaml`](engines.example.yaml).
- `gateway.yaml`: defines global timeouts/TTL, reusable `macros`, `models` (each explicitly bound via `engine: <id>` to a managed `cmd` or external `proxy`), and exclusive swapping `groups`. See [`gateway.example.yaml`](gateway.example.yaml).

## Gateway Endpoints

| Category | Endpoints |
| --- | --- |
| Status & Control | `GET /health`, `GET /api/version`, `GET /api/engines`, `GET /running`, `POST /api/config/reload`, `POST /api/models/unload`, `POST /api/models/unload/{model}` |
| Telemetry & Logs | `GET /api/hardware`, `GET /api/performance`, `GET /api/metrics/stats`, `GET /api/metrics/activity`, `GET /api/events/logs` (SSE) |
| OpenAI-Compatible | `GET /v1/models`, `POST /v1/chat/completions`, `POST /v1/completions`, `POST /v1/responses`, `POST /v1/embeddings` |
| Anthropic-Compatible | `POST /v1/messages`, `POST /v1/messages/count_tokens` |
| Multimodal & Passthrough | `POST /v1/audio/{transcriptions,translations,speech}`, `POST /v1/images/generations`, `POST /v1/videos/generations`, `ANY /upstream/{model}/*` |

## Acknowledgments

TensorPortal draws architectural inspiration from:

- **[llama-swap](https://github.com/mostlygeek/llama-swap)** — for pioneering lightweight, macro-driven YAML model hot-swapping and exclusive group lifecycle semantics for local inference servers.
- **llama-swap-tray** — for inspiring the system-tray desktop companion workflow for local model gateways.

## License

Licensed under the **Apache License 2.0**. See [LICENSE](LICENSE) and [NOTICE](NOTICE) for details.
