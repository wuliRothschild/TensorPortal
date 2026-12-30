<div align="center">

# TensorPortal

**本地大模型原生网关与多端口 AI 桌面工作台**

[English](README.md) | [简体中文](README.zh-CN.md)

[![版本](https://img.shields.io/badge/version-v0.1.0-FF5A1F?style=flat-square)](https://github.com/wuliRothschild/TensorPortal/releases/tag/v0.1.0)
[![许可证](https://img.shields.io/badge/license-Apache--2.0-blue?style=flat-square)](LICENSE)
[![技术栈](https://img.shields.io/badge/Tauri%202-Rust%20%2B%20Vue%203-24C8DB?style=flat-square)](https://tauri.app)

</div>

---

## 简介

**TensorPortal** 是一款开箱即用的本地 AI 推理网关与桌面工作台，通过单一统一入口（默认 `http://127.0.0.1:8848`）按需拉起、热切换、监控并调试多个本地大模型与多模态后端服务。

项目基于 **Tauri 2**、内嵌 **Rust（`axum`）原生网关** 与 **Vue 3 + TypeScript** 前端构建，无需依赖任何外部代理进程，即可原生提供 **OpenAI 兼容** 与 **Anthropic Messages** 流式接口、GPU 互斥独占切换、闲置 TTL 自动卸载以及多通道实时日志。

## 核心特性

- **内嵌原生 Rust 网关（`axum`）**
  - 统一路由：`/v1/chat/completions`、`/v1/completions`、`/v1/responses`、`/v1/embeddings`、`/v1/messages`、`/v1/messages/count_tokens`、`/v1/audio/{transcriptions,translations,speech}`、`/v1/images/generations`、`/v1/videos/generations` 及 `/upstream/{model}/*`。
  - 支持 `${PORT}` 与自定义 `macros` 宏展开、模型别名、`stripParams` / `setParams` 参数覆写，以及外部已运行端口代理模式。
  - 支持 GPU 互斥独占组（`swap` / `exclusive` / `persistent`）、全局/单模型闲置 TTL 自动卸载；Windows 平台基于 **Win32 Job Object** 监管子进程树，退出时不残留孤儿后端进程。
- **可视化 YAML 与引擎配置器**
  - 基于 `eemeli/yaml` Document AST 对 `gateway.yaml` 做局部节点级读写，完整保留原有注释、宏定义与未修改模型块。
  - 内置引擎 JSON 树形编辑器、结构化 CLI 参数编辑器与 `--help` 参数自动自省拾取器。
- **后端引擎中心与能力探针**
  - 统一接入受管本地引擎（`llama.cpp`、`NInfer`、`Strata`、`PolyStrata` 及自定义二进制/脚本）与外部 HTTP/WebSocket 服务（如 `vLLM`、`ComfyUI`、`audio.cpp`）。
  - 支持按模态（`text`、`vision`、`translate`、`embedding`、`asr`、`asr-stream`、`tts`、`image`、`video`）逐项发起实时端点探针与能力确认。
- **硬件遥测、实时日志与内置对话台**
  - 实时监测 GPU / 显存 / 功耗 / 温度 / CPU / 内存状态与推理速率（prefill / decode `tok/s`）。
  - 三通道 SSE 实时日志（`proxy`、`upstream`、`gateway`），支持关键字过滤与性能行高亮。
  - 内置 Playground，可直接对本地模型发起交互测试。
- **系统托盘、开机自启与 8 套外观主题**
  - 单实例桌面应用，配备三态托盘图标（`active` / `idle` / `offline`）、关闭最小化到托盘，以及 Windows 计划任务登录自启脚本（`scripts/toggle-autostart.ps1`）。
  - 内置 8 套主题——**精工系列**（瑞士光学精密仪 `Swiss Optical`、液态水银玻璃 `Liquid Mercury`、Hi-Fi 工作室控台 `Studio Console`、象牙白陶建筑感 `Ceramic Arch`）与 **经典系列**（`Obsidian`、`Liquid Glass`、`Aurora`、`Daylight`），支持强调色、材质、壁纸、动效与紧凑度调节。

## 架构概览

```text
+-------------------------------------------------------------------+
|               TensorPortal 桌面端 (Tauri 2 + Vue 3)               |
|   模型管理 · 引擎中心 · YAML 可视化编辑 · 监控 · 日志 · Playground  |
+-------------------------------+-----------------------------------+
                                | Tauri IPC + HTTP/SSE
                                v
+-------------------------------------------------------------------+
|                   内嵌原生 Rust 网关 (axum)                       |
|   OpenAI /v1/*  ·  Anthropic /v1/messages  ·  /api/* 遥测接口     |
|     进程监管器（闲置 TTL · 互斥独占组 · Win32 Job Object）         |
+-------------------+---------------------------+-------------------+
                    | 受管子进程                | HTTP 反向代理
                    v                           v
      llama.cpp / NInfer / Strata / ...     vLLM / ComfyUI / ...
```

## 快速开始

### 方式一：直接下载预编译程序（Windows x64）

1. 前往 [Releases](https://github.com/wuliRothschild/TensorPortal/releases/tag/v0.1.0) 页面下载 `TensorPortal-v0.1.0-windows-x64.exe`。
2. 参考 [`engines.example.yaml`](engines.example.yaml) 与 [`gateway.example.yaml`](gateway.example.yaml) 在程序同目录创建 `engines.yaml` 与 `gateway.yaml`，修改为你本机的推理引擎与模型权重路径。
3. 启动程序后，将任意 OpenAI 或 Anthropic 兼容客户端的 Base URL 指向 `http://127.0.0.1:8848` 即可（API Key 可填任意非空占位值）。

### 方式二：从源码构建

**环境要求**：Node.js `>= 20`、`pnpm`、Rust stable 工具链及 [Tauri 2 系统依赖](https://v2.tauri.app/start/prerequisites/)。

```bash
git clone https://github.com/wuliRothschild/TensorPortal.git
cd TensorPortal
cp engines.example.yaml engines.yaml   # 声明本机受管或外部端口引擎
cp gateway.example.yaml gateway.yaml   # 按本机路径编辑引擎与模型配置
pnpm install

# 开发模式（热重载桌面端）
pnpm tauri dev

# 纯浏览器界面预览（内置脱敏示例数据与遥测）
pnpm dev

# 生产构建（通过 Tauri custom-protocol 内嵌前端 dist/ 资源）
pnpm tauri build --no-bundle
```

## 配置文件说明

- `tensorportal.config.json`：默认 `configPath`（`gateway.yaml`）与网关监听地址 `listenAddr`（`127.0.0.1:8848`）。
- `engines.yaml`：声明式零硬编码引擎注册表（`discovery` 发现规则、`configStyle`、`cmdTemplate`、`capabilities`），支持直接改写 YAML 或在「扩展」界面热增删改而无需重新编译，完整示例见 [`engines.example.yaml`](engines.example.yaml)。
- `gateway.yaml`：配置全局超时/TTL、`macros` 宏、`models`（每个模型显式通过 `engine: <id>` 绑定引擎）以及互斥切换 `groups`，完整示例见 [`gateway.example.yaml`](gateway.example.yaml)。

## 网关接口一览

| 类别 | 接口路径 |
| --- | --- |
| 状态与控制 | `GET /health`、`GET /api/version`、`GET /api/engines`、`GET /running`、`POST /api/config/reload`、`POST /api/models/unload`、`POST /api/models/unload/{model}` |
| 遥测与日志 | `GET /api/hardware`、`GET /api/performance`、`GET /api/metrics/stats`、`GET /api/metrics/activity`、`GET /api/events/logs`（SSE） |
| OpenAI 兼容 | `GET /v1/models`、`POST /v1/chat/completions`、`POST /v1/completions`、`POST /v1/responses`、`POST /v1/embeddings` |
| Anthropic 兼容 | `POST /v1/messages`、`POST /v1/messages/count_tokens` |
| 多模态与透传 | `POST /v1/audio/{transcriptions,translations,speech}`、`POST /v1/images/generations`、`POST /v1/videos/generations`、`ANY /upstream/{model}/*` |

## 致谢

TensorPortal 的核心设计灵感源自以下优秀项目：

- **[llama-swap](https://github.com/mostlygeek/llama-swap)** — 轻量优雅的 YAML 宏驱动本地模型热切换与互斥组生命周期设计。
- **llama-swap-tray** — 为本地模型网关桌面托盘化管理体验提供的思路启发。

## 许可证

本项目基于 **Apache License 2.0** 开源，详见 [LICENSE](LICENSE) 与 [NOTICE](NOTICE)。
