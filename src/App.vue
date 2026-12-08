<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import ExtensionsView from "./components/ExtensionsView.vue";
import LogsView from "./components/LogsView.vue";
import ModelsView from "./components/ModelsView.vue";
import MonitorView from "./components/MonitorView.vue";
import PlaygroundView from "./components/PlaygroundView.vue";
import SettingsView from "./components/SettingsView.vue";
import TitleBar from "./components/TitleBar.vue";
import ToastHost from "./components/ToastHost.vue";
import {
  connectGatewayLogStreams,
  fetchGatewaySnapshot,
  loadGatewayModel,
  unloadAllGatewayModels,
  unloadGatewayModel,
  type LogSource,
} from "./services/api";
import { bridge } from "./services/bridge";
import { ensurePlaygroundModel, setPlaygroundSelection } from "./services/playgroundStore";
import { THEME_PRESETS, applyThemePresetDefaults } from "./services/themes";
import type {
  ActivityRow,
  AppSettings,
  BackendEngine,
  CapabilityProbeMethod,
  CapabilityStatus,
  EngineCapability,
  GatewayStatus,
  GpuSample,
  HardwareInfo,
  MetricsStats,
  ModelEntry,
  ResolvedGatewayPaths,
  TabId,
  ThemePreset,
  ToastItem,
} from "./types";

const isTauriRuntime = Boolean(
  typeof window !== "undefined" && (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__
);

const initialPreviewQs = !isTauriRuntime && typeof window !== "undefined"
  ? new URLSearchParams(window.location.search)
  : null;
const initialPreviewTab = (initialPreviewQs?.get("previewTab") || "models") as TabId;

const activeTab = ref<TabId>(initialPreviewTab);
const settings = ref<AppSettings | null>(null);
const resolvedPaths = ref<ResolvedGatewayPaths | null>(null);
const gatewayStatus = ref<GatewayStatus | null>(null);
const autostartEnabled = ref(false);
const wallpaperDataUrl = ref("");
const appMemoryMb = ref(0);

const version = ref("-");
const models = ref<ModelEntry[]>([]);
const selectedModelId = ref("");

/** Engine Hub -> ModelsView 的跨视图新建请求（Engines 卡片「为此引擎新建模型」）。 */
const pendingCreateEngine = ref<BackendEngine | null>(null);
/** 浏览器预览/深链：常开模型 YAML 预览编辑器（?previewEditor=1）。 */
const previewEditorModal = ref(false);

const hardware = ref<HardwareInfo>({});
const gpuHistory = ref<GpuSample[]>([]);
const stats = ref<MetricsStats>({});
const activity = ref<ActivityRow[]>([]);
const upstreamLogs = ref("");
const proxyLogs = ref("");
const httpLogs = ref("");
const logStreamConnected = ref(false);

const loadingModel = ref("");
const busy = ref(false);
const toasts = ref<ToastItem[]>([]);

const MAX_LOG_CHARS = 180_000;
let toastSeq = 0;
let pollTimer: number | undefined;
let stopLogStream: (() => void) | undefined;
let activeLogUrl = "";
let unlistenTick: (() => void) | undefined;
let unlistenAuto: (() => void) | undefined;

function pushToast(kind: ToastItem["kind"], text: string) {
  const id = ++toastSeq;
  toasts.value.push({ id, kind, text });
  setTimeout(() => {
    toasts.value = toasts.value.filter((t) => t.id !== id);
  }, 3600);
}

function hexToRgbTuple(hex: string): string {
  const cleaned = hex.replace("#", "").trim();
  if (cleaned.length === 6) {
    const r = parseInt(cleaned.slice(0, 2), 16);
    const g = parseInt(cleaned.slice(2, 4), 16);
    const b = parseInt(cleaned.slice(4, 6), 16);
    if (!Number.isNaN(r) && !Number.isNaN(g) && !Number.isNaN(b)) {
      return `${r}, ${g}, ${b}`;
    }
  }
  return "56, 189, 248";
}

async function applyAppearanceVars(cfg: AppSettings) {
  const ap = cfg.appearance;
  const root = document.documentElement;
  root.setAttribute("data-theme", ap.theme);
  root.setAttribute("data-material", ap.material);
  root.setAttribute("data-motion", ap.motionLevel);
  root.setAttribute("data-density", ap.compactDensity ? "compact" : "normal");

  root.style.setProperty("--accent", ap.accentColor);
  root.style.setProperty("--accent-rgb", hexToRgbTuple(ap.accentColor));
  root.style.setProperty("--glass-alpha", String(ap.glassOpacity));
  root.style.setProperty("--glass-blur", `${ap.blurPx}px`);
  root.style.setProperty("--wall-alpha", String(ap.wallpaperOpacity));
  root.style.setProperty("--wall-blur", `${ap.wallpaperBlur}px`);

  if (ap.wallpaperPath && isTauriRuntime) {
    try {
      wallpaperDataUrl.value = await bridge.readWallpaperDataUrl(ap.wallpaperPath);
    } catch {
      wallpaperDataUrl.value = "";
    }
  } else {
    wallpaperDataUrl.value = "";
  }

  const hasBackdrop = Boolean(ap.artBackdrop || wallpaperDataUrl.value);
  root.classList.toggle("has-art", hasBackdrop);
}

const gatewayBaseUrl = computed(() => {
  if (gatewayStatus.value?.baseUrl) return gatewayStatus.value.baseUrl;
  const addr = settings.value?.gateway.listenAddr || "127.0.0.1:8848";
  return `http://${addr.replace(/^0\.0\.0\.0:/, "127.0.0.1:")}`;
});

const runningModels = computed(() =>
  models.value.filter((m) => m.isRunning).map((m) => m.id)
);

const latestGpu = computed(() =>
  gpuHistory.value.length ? gpuHistory.value[gpuHistory.value.length - 1] : null
);

const activeThemeMeta = computed(() => {
  const id = settings.value?.appearance.theme || "obsidian";
  return THEME_PRESETS.find((t) => t.id === id) || THEME_PRESETS[0];
});

const showArtBackdrop = computed(() =>
  Boolean(settings.value?.appearance.artBackdrop) && !wallpaperDataUrl.value
);

async function refreshSnapshot() {
  if (!isTauriRuntime) return;
  try {
    const [gw, snap, mem] = await Promise.all([
      bridge.getGatewayStatus(),
      fetchGatewaySnapshot(gatewayBaseUrl.value).catch(() => null),
      bridge.getAppMemoryMb().catch(() => 0),
    ]);
    gatewayStatus.value = gw;
    appMemoryMb.value = mem;

    if (snap) {
      version.value = snap.version;
      models.value = snap.models;
      hardware.value = snap.hardware;
      gpuHistory.value = snap.gpuStats;
      stats.value = snap.stats;
      activity.value = snap.activity;
      if (!selectedModelId.value && snap.models.length) {
        selectedModelId.value = snap.models[0].id;
      }
      ensurePlaygroundModel(snap.models);
    }
  } catch {
    // quiet during transient startup
  }
}

function trimTail(s: string): string {
  return s.length > MAX_LOG_CHARS ? s.slice(-MAX_LOG_CHARS) : s;
}

function resetLogBuffers() {
  upstreamLogs.value = "";
  proxyLogs.value = "";
  httpLogs.value = "";
}

function appendLogChunk(source: LogSource, chunk: string) {
  if (source === "upstream") upstreamLogs.value = trimTail(upstreamLogs.value + chunk);
  else if (source === "proxy") proxyLogs.value = trimTail(proxyLogs.value + chunk);
  else if (source === "http") httpLogs.value = trimTail(httpLogs.value + chunk);
}

function connectLogs(force = false) {
  if (!isTauriRuntime) return;
  const url = gatewayBaseUrl.value;
  if (!force && stopLogStream && activeLogUrl === url) return;
  stopLogStream?.();
  activeLogUrl = url;
  stopLogStream = connectGatewayLogStreams(url, {
    onReset: resetLogBuffers,
    onChunk: appendLogChunk,
    onStatus: (ok) => {
      logStreamConnected.value = ok;
    },
  });
}

async function handleSaveSettings(next: AppSettings) {
  if (!isTauriRuntime) {
    settings.value = next;
    await applyAppearanceVars(next);
    return;
  }
  try {
    const saved = await bridge.saveSettings(next);
    settings.value = saved;
    resolvedPaths.value = await bridge.resolveGatewayPaths(saved);
    await applyAppearanceVars(saved);
    connectLogs();
  } catch (e) {
    pushToast("error", `保存配置失败: ${String(e)}`);
  }
}

async function handleLoadModel(id: string) {
  loadingModel.value = id;
  pushToast("info", `正在拉起 ${id} ...`);
  try {
    await loadGatewayModel(gatewayBaseUrl.value, id);
    pushToast("success", `${id} 已就绪`);
  } catch (e) {
    pushToast("error", `加载 ${id} 失败: ${(e as Error).message}`);
  } finally {
    loadingModel.value = "";
    await refreshSnapshot();
  }
}

async function handleUnloadModel(id: string) {
  busy.value = true;
  try {
    await unloadGatewayModel(gatewayBaseUrl.value, id);
    pushToast("info", `已卸载 ${id}`);
  } catch (e) {
    pushToast("error", `卸载失败: ${(e as Error).message}`);
  } finally {
    busy.value = false;
    await refreshSnapshot();
  }
}

async function handleUnloadAll() {
  busy.value = true;
  try {
    await unloadAllGatewayModels(gatewayBaseUrl.value);
    pushToast("success", "已发出全局显存卸载指令");
  } catch (e) {
    pushToast("error", `卸载失败: ${(e as Error).message}`);
  } finally {
    busy.value = false;
    await refreshSnapshot();
  }
}

function handleGoPlayground(id: string, effort?: string) {
  setPlaygroundSelection(models.value, id, effort);
  activeTab.value = "playground";
}

async function handleToggleAutostart() {
  try {
    const res = await bridge.setAutostartEnabled(!autostartEnabled.value);
    autostartEnabled.value = res.enabled;
    pushToast(res.cancelled ? "warn" : "success", res.message);
  } catch (e) {
    pushToast("error", String(e));
  }
}

async function handleStartGateway() {
  try {
    gatewayStatus.value = await bridge.startGateway();
    pushToast("success", "已启动 TensorPortal 原生网关");
    await refreshSnapshot();
    connectLogs(true);
  } catch (e) {
    pushToast("error", String(e));
  }
}

async function handleRestartGateway() {
  try {
    gatewayStatus.value = await bridge.restartGateway();
    pushToast("success", "已重启 TensorPortal 原生网关");
    await refreshSnapshot();
    connectLogs(true);
  } catch (e) {
    pushToast("error", String(e));
  }
}

async function handleStopGateway() {
  try {
    gatewayStatus.value = await bridge.stopGateway();
    pushToast("info", "已卸载模型并停止原生网关");
    await refreshSnapshot();
  } catch (e) {
    pushToast("error", String(e));
  }
}

/* ---------------------------------------------------------------------------
 * Browser preview fixtures: Engine Hub registry (multi-backend capability map)
 * -------------------------------------------------------------------------*/

function previewCap(
  id: string,
  name: string,
  category: string,
  endpointPath: string,
  probeMethod: CapabilityProbeMethod,
  status: CapabilityStatus,
  evidence: string,
  probePayload = ""
): EngineCapability {
  return {
    id,
    name,
    category,
    endpointPath,
    probeMethod,
    probePayload,
    confirmed: status === "confirmed",
    status,
    evidence,
    lastCheckedAt: "2026-02-18T09:24:00Z",
  };
}

function previewEngine(
  id: string,
  name: string,
  engineFamily: string,
  version: string,
  baseUrl: string,
  healthPath: string,
  capabilities: EngineCapability[],
  opts: Partial<BackendEngine> = {}
): BackendEngine {
  return {
    id,
    name,
    engineFamily,
    version,
    integrationMode: "managed-process",
    configStyle: "json-config",
    executablePath: `runtime\\${id}\\${id}.exe`,
    wrapperScriptPath: "",
    workingDir: `runtime\\${id}`,
    configDir: `runtime\\${id}`,
    baseUrl,
    healthPath,
    modelsPath: "/v1/models",
    helpFlag: "--help",
    versionFlag: "--version",
    defaultCheckEndpoint: healthPath,
    cmdTemplate: `{exe} --config config.json`,
    envDefaults: { CUDA_VISIBLE_DEVICES: "0" },
    capabilities,
    enabled: true,
    notes: "",
    ...opts,
  };
}

function buildPreviewEngines(): BackendEngine[] {
  return [
    previewEngine(
      "ninfer",
      "NInfer",
      "NInfer",
      "sm_89 + KVMem v3",
      "http://127.0.0.1:18204",
      "/v1/models",
      [
        previewCap("ninfer-text", "指令 / 推理 Chat", "text", "/v1/chat/completions", "POST", "confirmed", "200 OK · first token 210ms", '{"model":"__MODEL__","messages":[{"role":"user","content":"ping"}]}'),
        previewCap("ninfer-vision", "多模态视觉理解", "vision", "/v1/chat/completions", "POST", "confirmed", "200 OK · image_url accepted", '{"model":"__MODEL__","messages":[{"role":"user","content":[{"type":"image_url","image_url":{"url":"data:image/png;base64,..."}}]}]}'),
        previewCap("ninfer-translate", "翻译流水线", "translate", "/v1/chat/completions", "POST", "manual", "手工验证通过 · 多语种翻译端点"),
        previewCap("ninfer-asr", "语音识别（离线脚本）", "asr", "/v1/audio/transcriptions", "POST", "unknown", "尚未探针 · 端口未监听"),
        previewCap("ninfer-tts", "语音合成", "tts", "/v1/audio/speech", "POST", "unknown", "尚未探针"),
      ],
      { configStyle: "json-config", envDefaults: { CUDA_VISIBLE_DEVICES: "0", NINFER_KV_MEM: "128K" } }
    ),
    previewEngine(
      "strata",
      "Strata",
      "Strata",
      "0.1.70",
      "http://127.0.0.1:18210",
      "/v1/models",
      [
        previewCap("strata-text", "指令 / 推理 Chat", "text", "/v1/chat/completions", "POST", "confirmed", "200 OK · 1640 tok/s prefill"),
        previewCap("strata-vision", "弹性显存视觉驻留", "vision", "/v1/chat/completions", "POST", "confirmed", "200 OK · gpu-elastic residency"),
        previewCap("strata-embed", "向量嵌入", "embedding", "/v1/embeddings", "POST", "unknown", "尚未探针 · 端点待确认"),
        previewCap("strata-image", "图像生成", "image", "/v1/images/generations", "POST", "unknown", "尚未探针 · 需 diffusion 后端"),
        previewCap("strata-video", "视频生成", "video", "/v1/videos/generations", "POST", "unknown", "尚未探针 · 需 diffusion 后端"),
      ],
      { configStyle: "cli-args", envDefaults: { STRATA_KV_CACHE: "int8" } }
    ),
    previewEngine(
      "polystrata",
      "PolyStrata",
      "PolyStrata",
      "0.19.poly1",
      "http://127.0.0.1:18216",
      "/v1/models",
      [
        previewCap("polystrata-text", "多专家混合 Chat", "text", "/v1/chat/completions", "POST", "confirmed", "200 OK · 8 parallel slots"),
        previewCap("polystrata-vision", "视觉驻留推理", "vision", "/v1/chat/completions", "POST", "manual", "ICEv2 25G 手工验证通过"),
        previewCap("polystrata-asr-stream", "流式语音识别", "asr-stream", "/v1/audio/stream", "WS", "unknown", "WS 握手未验证"),
        previewCap("polystrata-translate", "流式翻译", "translate", "/v1/chat/completions", "POST", "unknown", "尚未探针"),
      ],
      { configStyle: "cli-args", envDefaults: { STRATA_ICE: "v2" } }
    ),
    previewEngine(
      "llamacpp",
      "llama.cpp",
      "llama.cpp",
      "b4821",
      "http://127.0.0.1:18220",
      "/health",
      [
        previewCap("llamacpp-text", "GGUF Chat", "text", "/v1/chat/completions", "POST", "confirmed", "200 OK · 96 tok/s"),
        previewCap("llamacpp-translate", "本地翻译", "translate", "/v1/chat/completions", "POST", "manual", "手工验证 · GGUF dialogue"),
        previewCap("llamacpp-asr", "whisper.cpp 转写", "asr", "/v1/audio/transcriptions", "POST", "unknown", "尚未探针"),
        previewCap("llamacpp-tts", "Piper TTS", "tts", "/v1/audio/speech", "POST", "unknown", "尚未探针"),
        previewCap("llamacpp-embed", "GGUF 嵌入", "embedding", "/v1/embeddings", "POST", "confirmed", "200 OK · 1024 dim"),
      ],
      { configStyle: "cli-args", helpFlag: "--help", versionFlag: "--version" }
    ),
    previewEngine(
      "audiocpp",
      "audio.cpp",
      "audio.cpp",
      "0.7.2",
      "http://127.0.0.1:18224",
      "/health",
      [
        previewCap("audiocpp-asr", "离线语音识别", "asr", "/v1/audio/transcriptions", "POST", "confirmed", "200 OK · 1.4x realtime", '{"model":"__MODEL__","file":"@audio"}'),
        previewCap("audiocpp-asr-stream", "实时流式识别", "asr-stream", "/v1/audio/stream", "WS", "confirmed", "WS 101 · partial frames ok"),
        previewCap("audiocpp-tts", "神经语音合成", "tts", "/v1/audio/speech", "POST", "confirmed", "200 OK · audio/mpeg 48kHz"),
        previewCap("audiocpp-translate", "语音同传翻译", "translate", "/v1/audio/translate", "POST", "manual", "手工验证 · 中英互译"),
        previewCap("audiocpp-video", "音轨分离 / 视频音轨", "video", "/v1/video/audio", "POST", "unknown", "尚未探针"),
      ],
      { integrationMode: "external-port", configStyle: "external-api", executablePath: "", envDefaults: {} }
    ),
    previewEngine(
      "comfyui",
      "ComfyUI",
      "ComfyUI",
      "0.3.40",
      "http://127.0.0.1:18228",
      "/system_stats",
      [
        previewCap("comfyui-image", "图像生成工作流", "image", "/prompt", "POST", "confirmed", "200 OK · prompt_id returned"),
        previewCap("comfyui-video", "视频生成工作流", "video", "/prompt", "POST", "unknown", "尚未探针 · workflow 待导入"),
        previewCap("comfyui-vision", "视觉反推 / 打标", "vision", "/prompt", "POST", "manual", "手工验证 · WD14 tagger"),
        previewCap("comfyui-text", "LLM 节点桥接", "text", "/v1/chat/completions", "POST", "unknown", "尚未探针 · 桥接节点未启用"),
      ],
      {
        integrationMode: "external-port",
        configStyle: "external-api",
        executablePath: "",
        baseUrl: "http://127.0.0.1:18228",
        envDefaults: {},
      }
    ),
  ];
}

function hydrateBrowserPreview(
  themeParam: ThemePreset,
  tabParam: TabId,
  artParam: string | null,
  compactParam: string | null
) {
  const validTheme = THEME_PRESETS.some((t) => t.id === themeParam) ? themeParam : "swiss-optical";
  const previewSettings: AppSettings = {
    gateway: {
      configPath: "gateway.yaml",
      listenAddr: "127.0.0.1:8848",
      autoStartGateway: true,
      closeToTray: true,
    },
    appearance: {
      theme: validTheme,
      material: "solid",
      accentColor: "#FF5A1F",
      glassOpacity: 0.9,
      blurPx: 20,
      wallpaperPath: "",
      wallpaperOpacity: 0.28,
      wallpaperBlur: 10,
      artBackdrop: validTheme === "liquid-mercury",
      motionLevel: "rich",
      compactDensity: false,
    },
    // AppSettings 仍要求 extensions 字段（服务扩展注册表），保留空数组。
    extensions: [],
    // Engine Hub：多后端引擎注册表（含 text / translate / vision / asr /
    // asr-stream / tts / image / video 能力与 confirmed / unknown / manual 状态）。
    engines: buildPreviewEngines(),
  };
  applyThemePresetDefaults(previewSettings.appearance, validTheme);
  if (artParam === "0" || artParam === "false") {
    previewSettings.appearance.artBackdrop = false;
  } else if (artParam === "1" || artParam === "true") {
    previewSettings.appearance.artBackdrop = true;
  }
  if (compactParam === "1" || compactParam === "true") {
    previewSettings.appearance.compactDensity = true;
  } else if (compactParam === "0" || compactParam === "false") {
    previewSettings.appearance.compactDensity = false;
  }
  settings.value = previewSettings;
  activeTab.value = tabParam;
  version.value = "0.1.0";
  appMemoryMb.value = 68.4;
  gatewayStatus.value = {
    online: true,
    managedByApp: true,
    pid: 12048,
    baseUrl: "http://127.0.0.1:8848",
    runningModels: ["Qwen2.5-14B-Instruct"],
    configExists: true,
    configPath: previewSettings.gateway.configPath,
    engineMode: "tensorportal-native",
  };
  models.value = [
    { id: "Qwen2.5-14B-Instruct", name: "Qwen/Qwen2.5-14B-Instruct-GGUF", description: "llama.cpp-32K-chat", contextWindow: 32768, ctxLabel: "32K", engineShort: "llama.cpp", customQuantized: false, efforts: ["off", "low", "medium", "high"], meta: { context_window: 32768, max_output_tokens: 8192, engine: "llama.cpp", quantization: "Q4_K_M", kv_cache: "q8_0", vision_residency: "none", concurrency: 4, custom_quantized: false }, isRunning: true },
    { id: "Qwen2.5-VL-7B-Instruct", name: "Qwen/Qwen2.5-VL-7B-Instruct-GGUF", description: "llama.cpp-32K-vision", contextWindow: 32768, ctxLabel: "32K", engineShort: "llama.cpp", customQuantized: false, efforts: ["off", "low", "medium"], meta: { context_window: 32768, max_output_tokens: 8192, engine: "llama.cpp", quantization: "Q4_K_M", kv_cache: "q8_0", vision_residency: "gpu", concurrency: 2, custom_quantized: false }, isRunning: false },
    { id: "DeepSeek-R1-Distill-32B", name: "deepseek-ai/DeepSeek-R1-Distill-Qwen-32B", description: "llama.cpp-64K-reasoning", contextWindow: 65536, ctxLabel: "64K", engineShort: "llama.cpp", customQuantized: false, efforts: ["low", "medium", "high"], meta: { context_window: 65536, max_output_tokens: 16384, engine: "llama.cpp", quantization: "Q4_K_M", kv_cache: "q8_0", vision_residency: "none", concurrency: 2, custom_quantized: false }, isRunning: false },
    { id: "Llama-3.3-70B-Instruct", name: "meta-llama/Llama-3.3-70B-Instruct", description: "External-128K-chat", contextWindow: 131072, ctxLabel: "128K", engineShort: "vLLM", customQuantized: false, efforts: ["off", "on"], meta: { context_window: 131072, max_output_tokens: 16384, engine: "vLLM", quantization: "FP8", kv_cache: "fp8", vision_residency: "none", concurrency: 8, custom_quantized: false }, isRunning: false },
    { id: "BGE-M3-Embedding", name: "BAAI/bge-m3", description: "llama.cpp-8K-embedding", contextWindow: 8192, ctxLabel: "8K", engineShort: "llama.cpp", customQuantized: false, efforts: [], meta: { context_window: 8192, max_output_tokens: 0, engine: "llama.cpp", quantization: "F16", kv_cache: "f16", vision_residency: "none", concurrency: 8, custom_quantized: false }, isRunning: false },
  ];
  selectedModelId.value = "Qwen2.5-14B-Instruct";
  hardware.value = { cpu: { model: "Example Desktop CPU (16-Core)", physical_core_count: 16, logical_thread_count: 32 }, memory: { capacity_bytes: 64 * 1024 ** 3 }, operating_system: { name: "Windows 11" } };
  gpuHistory.value = [38, 42, 65, 74, 68, 72, 79, 82, 76, 84, 71, 78].map((u) => ({
    name: "Example Discrete GPU (24 GB)",
    mem_used_mb: 14200,
    mem_total_mb: 24576,
    gpu_util_pct: u,
    power_draw_w: 195 + u * 1.1,
    fan_speed_pct: 48,
    temperature_c: 61,
  }));
  stats.value = { total_requests: 128, total_input_tokens: 1240500, total_output_tokens: 96400 };
  activity.value = [
    { id: 1, model: "Qwen2.5-14B-Instruct", input_tokens: 4096, output_tokens: 512, prompt_tokens_per_second: 1420.5, tokens_per_second: 84.2, duration_ms: 8960 },
    { id: 2, model: "Qwen2.5-VL-7B-Instruct", input_tokens: 8192, output_tokens: 768, prompt_tokens_per_second: 1860.0, tokens_per_second: 112.4, duration_ms: 11240 },
  ];
  upstreamLogs.value = [
    "[llama-server] loaded model qwen2.5-14b-instruct-q4_k_m.gguf (4 parallel slots, ctx=32768)",
    "[llama-server] kv cache initialized: q8_0, flash attention enabled",
    "[llama-server] prompt 4096 tokens evaluated in 2.88 s (1420.5 tok/s), 512 generated in 6.08 s (84.2 tok/s)",
  ].join("\n");
  proxyLogs.value = [
    "[INFO] POST /v1/chat/completions model=Qwen2.5-14B-Instruct",
    "[INFO] attached upstream http://127.0.0.1:18201 healthy (4 parallel slots)",
    "[INFO] completed 200 OK duration=8.96s",
  ].join("\n");
  logStreamConnected.value = true;
}

onMounted(async () => {
  if (!isTauriRuntime) {
    const qs = new URLSearchParams(window.location.search);
    const pt = (qs.get("previewTheme") || "swiss-optical") as ThemePreset;
    const ptab = (qs.get("previewTab") || "models") as TabId;
    const part = qs.get("previewArt");
    const pcompact = qs.get("previewCompact");
    previewEditorModal.value = qs.get("previewEditor") === "1";
    hydrateBrowserPreview(pt, ptab, part, pcompact);
    if (settings.value) await applyAppearanceVars(settings.value);
    return;
  }

  const loaded = await bridge.loadSettings();
  settings.value = loaded;
  resolvedPaths.value = await bridge.resolveGatewayPaths(loaded);
  autostartEnabled.value = await bridge.getAutostartStatus();
  await applyAppearanceVars(loaded);

  await refreshSnapshot();
  connectLogs(true);

  unlistenTick = await bridge.onGatewayTick((st) => {
    const becameOnline = !gatewayStatus.value?.online && st.online;
    gatewayStatus.value = st;
    if (becameOnline && !logStreamConnected.value) {
      connectLogs(true);
    }
  });
  unlistenAuto = await bridge.onAutostartChanged((res) => {
    autostartEnabled.value = res.enabled;
    pushToast(res.cancelled ? "warn" : "success", res.message);
  });

  pollTimer = window.setInterval(async () => {
    await refreshSnapshot();
  }, 3000);
});

onUnmounted(() => {
  if (pollTimer) clearInterval(pollTimer);
  stopLogStream?.();
  unlistenTick?.();
  unlistenAuto?.();
});
</script>

<template>
  <div :class="['tp-viewport', { 'has-art': showArtBackdrop || Boolean(wallpaperDataUrl) }]">
    <!-- Layer 0: Sibling Stage Canvas + Procedural SVG Art Backdrop -->
    <div class="tp-stage-bg" aria-hidden="true">
      <div :class="['tp-art-wallpaper', { 'is-on': showArtBackdrop }]">
        <svg viewBox="0 0 1600 1000" preserveAspectRatio="xMidYMid slice">
          <defs>
            <radialGradient id="tpArtOrb1" cx="24%" cy="22%" r="48%">
              <stop offset="0%" stop-color="#38bdf8" stop-opacity="0.72" />
              <stop offset="55%" stop-color="#6366f1" stop-opacity="0.32" />
              <stop offset="100%" stop-color="#0b1020" stop-opacity="0" />
            </radialGradient>
            <radialGradient id="tpArtOrb2" cx="76%" cy="32%" r="46%">
              <stop offset="0%" stop-color="#f472b6" stop-opacity="0.62" />
              <stop offset="50%" stop-color="#a855f7" stop-opacity="0.28" />
              <stop offset="100%" stop-color="#0b1020" stop-opacity="0" />
            </radialGradient>
            <radialGradient id="tpArtOrb3" cx="48%" cy="82%" r="55%">
              <stop offset="0%" stop-color="#fb923c" stop-opacity="0.54" />
              <stop offset="52%" stop-color="#14b8a6" stop-opacity="0.25" />
              <stop offset="100%" stop-color="#090d16" stop-opacity="0" />
            </radialGradient>
            <linearGradient id="tpPrismRibbon" x1="0%" y1="0%" x2="100%" y2="100%">
              <stop offset="0%" stop-color="#ffffff" stop-opacity="0.22" />
              <stop offset="48%" stop-color="#7dd3fc" stop-opacity="0.08" />
              <stop offset="100%" stop-color="#c084fc" stop-opacity="0.18" />
            </linearGradient>
          </defs>
          <rect width="1600" height="1000" fill="#0b1020" />
          <rect width="1600" height="1000" fill="url(#tpArtOrb1)" />
          <rect width="1600" height="1000" fill="url(#tpArtOrb2)" />
          <rect width="1600" height="1000" fill="url(#tpArtOrb3)" />
          <path
            d="M-80,690 C280,460 590,820 960,480 C1230,235 1440,390 1690,210 L1690,520 C1380,690 1120,540 830,770 C540,1000 220,760 -80,930 Z"
            fill="url(#tpPrismRibbon)"
          />
          <circle cx="1180" cy="260" r="190" fill="none" stroke="rgba(255,255,255,0.12)" stroke-width="1.5" />
          <circle cx="1180" cy="260" r="260" fill="none" stroke="rgba(125,211,252,0.09)" stroke-width="1" />
        </svg>
      </div>

      <div
        v-if="wallpaperDataUrl"
        class="tp-wallpaper"
        :style="{ backgroundImage: `url(${wallpaperDataUrl})` }"
      ></div>
      <div class="tp-ambient"></div>
      <div class="tp-reticle"></div>
    </div>

    <!-- Layer 1: Sculpted Glass / Machined Application Frame (refracts Layer 0 behind it) -->
    <div class="tp-frame">
      <div class="tp-swiss-frame" aria-hidden="true"></div>
      <div class="tp-prism-sheen" aria-hidden="true"></div>
      <div class="tp-rack-screws" aria-hidden="true">
        <span class="tp-rack-screw tl"></span>
        <span class="tp-rack-screw tr"></span>
        <span class="tp-rack-screw bl"></span>
        <span class="tp-rack-screw br"></span>
      </div>
      <div class="tp-ceramic-grille" aria-hidden="true"></div>

      <TitleBar
        v-model:active-tab="activeTab"
        :online="Boolean(gatewayStatus?.online)"
        :version="version"
        :running-models="runningModels"
        :models="models"
        :gpu-stat="latestGpu"
        :latest-activity="activity[0] || null"
        :busy="busy"
        @refresh="refreshSnapshot()"
        @unload-all="handleUnloadAll"
      />

      <main class="tp-body">
        <Transition name="view-fade" mode="out-in">
          <ModelsView
            v-if="activeTab === 'models'"
            key="models"
            v-model:selected-id="selectedModelId"
            :models="models"
            :loading-model="loadingModel"
            :busy="busy"
            :engines="settings?.engines || []"
            :external-create-engine="pendingCreateEngine"
            :preview-editor-open="previewEditorModal"
            @load-model="handleLoadModel"
            @unload-model="handleUnloadModel"
            @go-playground="handleGoPlayground"
            @models-changed="refreshSnapshot()"
            @consume-external-create="pendingCreateEngine = null"
            @toast="pushToast"
          />

          <MonitorView
            v-else-if="activeTab === 'monitor'"
            key="monitor"
            :gpu-history="gpuHistory"
            :hardware="hardware"
            :stats="stats"
            :activity="activity"
            :running-models="runningModels"
          />

          <PlaygroundView
            v-else-if="activeTab === 'playground'"
            key="playground"
            :models="models"
            :base-url="gatewayBaseUrl"
            @toast="pushToast"
            @refresh="refreshSnapshot"
          />

          <ExtensionsView
            v-else-if="activeTab === 'extensions' && settings"
            key="extensions"
            :settings="settings"
            :models="models"
            :gateway-url="gatewayBaseUrl"
            @save-settings="handleSaveSettings"
            @create-model-for-engine="(eng) => { pendingCreateEngine = eng; activeTab = 'models'; }"
            @toast="pushToast"
          />

          <LogsView
            v-else-if="activeTab === 'logs'"
            key="logs"
            :upstream-logs="upstreamLogs"
            :proxy-logs="proxyLogs"
            :http-logs="httpLogs"
            :connected="logStreamConnected"
            @reconnect="connectLogs(true)"
            @clear="resetLogBuffers"
            @toast="pushToast"
          />

          <SettingsView
            v-else-if="activeTab === 'settings' && settings"
            key="settings"
            :settings="settings"
            :gateway-status="gatewayStatus"
            :resolved-paths="resolvedPaths"
            :autostart-enabled="autostartEnabled"
            @update-settings="handleSaveSettings"
            @toggle-autostart="handleToggleAutostart"
            @start-gateway="handleStartGateway"
            @restart-gateway="handleRestartGateway"
            @stop-gateway="handleStopGateway"
            @toast="pushToast"
          />
        </Transition>
      </main>

      <footer class="tp-footer">
        <div class="row" style="gap: 12px">
          <span>TensorPortal Desktop · {{ gatewayBaseUrl }}</span>
          <span>|</span>
          <span>{{ runningModels.length ? `活跃: ${runningModels.join(", ")}` : `${models.length} 模型就绪 · 显存空闲` }}</span>
        </div>
        <div class="row" style="gap: 14px">
          <span>STYLE: {{ activeThemeMeta.footerLabel }}</span>
          <span>SSE: {{ logStreamConnected ? "CONNECTED" : "STANDBY" }}</span>
          <span>MEM: {{ appMemoryMb ? `${appMemoryMb.toFixed(1)} MB` : "-" }}</span>
        </div>
      </footer>

      <ToastHost :toasts="toasts" />
    </div>
  </div>
</template>
