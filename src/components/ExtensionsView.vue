<script setup lang="ts">
import { computed, reactive, ref } from "vue";
import {
  Activity,
  CheckCircle2,
  FolderOpen,
  Pencil,
  Play,
  Plus,
  Radar,
  RefreshCw,
  Search,
  Server,
  Terminal,
  Trash2,
  X,
} from "lucide-vue-next";
import { bridge } from "../services/bridge";
import type {
  AppSettings,
  BackendEngine,
  CapabilityCategory,
  CapabilityProbeMethod,
  CapabilityStatus,
  CapabilityVerificationResult,
  CliFlagSpec,
  EngineCapability,
  EngineIntrospectionResult,
  EngineProbeReport,
  ModelEntry,
} from "../types";

const props = defineProps<{
  settings: AppSettings;
  models: ModelEntry[];
  gatewayUrl: string;
}>();

const emit = defineEmits<{
  (e: "saveSettings", next: AppSettings): void;
  (e: "createModelForEngine", engine: BackendEngine): void;
  (e: "toast", kind: "info" | "success" | "warn" | "error", text: string): void;
}>();

/* ---------------------------------------------------------------- *
 * Pure data tables
 * ---------------------------------------------------------------- */

const CATEGORIES: Array<{ id: CapabilityCategory; zh: string }> = [
  { id: "text", zh: "文本生成" },
  { id: "translate", zh: "翻译" },
  { id: "vision", zh: "视觉" },
  { id: "asr", zh: "语音转写" },
  { id: "asr-stream", zh: "流式语音" },
  { id: "tts", zh: "语音合成" },
  { id: "image", zh: "图像生成" },
  { id: "video", zh: "视频生成" },
  { id: "embedding", zh: "向量/重排" },
  { id: "custom", zh: "自定义" },
];
const CATEGORY_LABEL: Record<string, string> = Object.fromEntries(CATEGORIES.map((c) => [c.id, c.zh]));
const PROBE_METHODS: CapabilityProbeMethod[] = ["GET", "POST", "OPTIONS", "WS", "MODELS", "CLI", "MANUAL"];
const STATUS_META: Record<CapabilityStatus, { label: string; glyph: string; tone: string }> = {
  confirmed: { label: "已确认", glyph: "✓", tone: "is-ok" },
  unknown: { label: "待确认", glyph: "?", tone: "is-wait" },
  failed: { label: "未通过", glyph: "✗", tone: "is-bad" },
  manual: { label: "手动", glyph: "●", tone: "is-gold" },
};

const CAP_DEFAULTS: Record<CapabilityCategory, { name: string; endpointPath: string; probeMethod: CapabilityProbeMethod; probePayload: string }> = {
  text: { name: "对话与文本生成", endpointPath: "/v1/chat/completions", probeMethod: "POST", probePayload: "choices" },
  translate: { name: "多语翻译", endpointPath: "/v1/chat/completions", probeMethod: "POST", probePayload: "choices" },
  vision: { name: "视觉理解", endpointPath: "/v1/chat/completions", probeMethod: "POST", probePayload: "choices" },
  asr: { name: "语音转写", endpointPath: "/v1/audio/transcriptions", probeMethod: "POST", probePayload: "text" },
  "asr-stream": { name: "流式语音转写", endpointPath: "/v1/realtime", probeMethod: "WS", probePayload: "transcript" },
  tts: { name: "语音合成", endpointPath: "/v1/audio/speech", probeMethod: "POST", probePayload: "audio" },
  image: { name: "图像生成", endpointPath: "/prompt", probeMethod: "POST", probePayload: "prompt_id" },
  video: { name: "视频生成", endpointPath: "/v1/video/generations", probeMethod: "POST", probePayload: "videos" },
  embedding: { name: "向量化", endpointPath: "/v1/embeddings", probeMethod: "POST", probePayload: "embedding" },
  custom: { name: "自定义能力", endpointPath: "", probeMethod: "GET", probePayload: "" },
};

interface EnginePreset {
  id: string;
  label: string;
  hint: string;
  family: string;
  mode: BackendEngine["integrationMode"];
  style: BackendEngine["configStyle"];
  baseUrl: string;
  healthPath: string;
  modelsPath: string;
  caps: CapabilityCategory[];
  executablePath?: string;
}

const PRESETS: EnginePreset[] = [
  { id: "ninfer", label: "NInfer", hint: "外部端口 · 自量化权重 + KVMem 分页", family: "NInfer", mode: "external-port", style: "external-api", baseUrl: "http://127.0.0.1:18204", healthPath: "/health", modelsPath: "/v1/models", caps: ["text", "vision", "embedding"] },
  { id: "strata", label: "Strata", hint: "外部端口 · DFlash2 投机 + 翻译", family: "Strata", mode: "external-port", style: "external-api", baseUrl: "http://127.0.0.1:18101", healthPath: "/health", modelsPath: "/v1/models", caps: ["text", "translate", "vision"] },
  { id: "polystrata", label: "PolyStrata", hint: "外部端口 · 多专家路由 / MTP 并发", family: "PolyStrata", mode: "external-port", style: "external-api", baseUrl: "http://127.0.0.1:18201", healthPath: "/health", modelsPath: "/v1/models", caps: ["text", "translate"] },
  { id: "llamacpp", label: "llama.cpp", hint: "本地受管 · cli-args · 文本/视觉/向量", family: "llama.cpp", mode: "managed-process", style: "cli-args", baseUrl: "http://127.0.0.1:8081", healthPath: "/health", modelsPath: "/v1/models", caps: ["text", "vision", "embedding"], executablePath: "runtime\\llama.cpp\\llama-server.exe" },
  { id: "audiocpp", label: "audio.cpp", hint: "本地受管 · ASR + 流式 + TTS", family: "audio.cpp", mode: "managed-process", style: "cli-args", baseUrl: "http://127.0.0.1:8082", healthPath: "/health", modelsPath: "/v1/models", caps: ["asr", "asr-stream", "tts"], executablePath: "runtime\\audio.cpp\\audio-server.exe" },
  { id: "comfyui", label: "ComfyUI", hint: "外部端口 · /prompt 工作流派发", family: "ComfyUI", mode: "external-port", style: "external-api", baseUrl: "http://127.0.0.1:8188", healthPath: "/system_stats", modelsPath: "/object_info", caps: ["image", "video", "custom"] },
  { id: "freevideo", label: "FreeVideo", hint: "外部端口 · 文/图生视频", family: "FreeVideo", mode: "external-port", style: "external-api", baseUrl: "http://127.0.0.1:8090", healthPath: "/health", modelsPath: "/v1/models", caps: ["video", "image"] },
  { id: "sglang", label: "SGLang", hint: "外部端口 · RadixAttention", family: "SGLang", mode: "external-port", style: "external-api", baseUrl: "http://127.0.0.1:30000", healthPath: "/health", modelsPath: "/v1/models", caps: ["text", "embedding"] },
  { id: "lmstudio", label: "LM Studio", hint: "外部端口 · 本地 OpenAI 兼容", family: "LM Studio", mode: "external-port", style: "external-api", baseUrl: "http://127.0.0.1:1234", healthPath: "/v1/models", modelsPath: "/v1/models", caps: ["text", "vision", "embedding"] },
  { id: "ollama", label: "Ollama", hint: "外部端口 · /api/tags 原生端点", family: "Ollama", mode: "external-port", style: "external-api", baseUrl: "http://127.0.0.1:11434", healthPath: "/api/tags", modelsPath: "/api/tags", caps: ["text", "embedding", "custom"] },
  { id: "custom", label: "自定义端口", hint: "空白模板 · 全部字段手工填写", family: "", mode: "external-port", style: "external-api", baseUrl: "http://127.0.0.1:8000", healthPath: "/health", modelsPath: "/v1/models", caps: [] },
];

/* ---------------------------------------------------------------- *
 * Factories & helpers
 * ---------------------------------------------------------------- */

const clone = <T,>(v: T): T => JSON.parse(JSON.stringify(v)) as T;
const stamp = () => new Date().toISOString();
const uid = (p: string) => `${p}-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
const joinUrl = (base: string, path: string) => `${(base || "").replace(/\/+$/, "")}${path || ""}`;

function makeCap(
  category: CapabilityCategory,
  name?: string,
  endpointPath?: string,
  probeMethod?: CapabilityProbeMethod,
  probePayload?: string
): EngineCapability {
  const d = CAP_DEFAULTS[category] ?? CAP_DEFAULTS.custom;
  return {
    id: uid(category),
    name: name ?? d.name,
    category,
    endpointPath: endpointPath ?? d.endpointPath,
    probeMethod: probeMethod ?? d.probeMethod,
    probePayload: probePayload ?? d.probePayload,
    confirmed: false,
    status: "unknown",
    evidence: "",
    lastCheckedAt: "",
  };
}

function blankEngine(): BackendEngine {
  return {
    id: "", name: "", engineFamily: "", version: "自动识别",
    integrationMode: "external-port", configStyle: "external-api",
    executablePath: "", wrapperScriptPath: "", workingDir: "", configDir: "",
    baseUrl: "http://127.0.0.1:8000", healthPath: "/health", modelsPath: "/v1/models",
    helpFlag: "--help", versionFlag: "--version", defaultCheckEndpoint: "/v1/models",
    cmdTemplate: "", envDefaults: {}, capabilities: [], enabled: true, notes: "",
  };
}

/* ---------------------------------------------------------------- *
 * Read-only views
 * ---------------------------------------------------------------- */

const engines = computed<BackendEngine[]>(() => props.settings.engines || []);
const activeCat = ref<CapabilityCategory | "all">("all");
const query = ref("");
const panelOpen = ref(false);
const editingId = ref("");

const categoryChips = computed(() => [
  { id: "all" as const, label: "全部", count: engines.value.length },
  ...CATEGORIES.map((c) => ({
    id: c.id,
    label: c.zh,
    count: engines.value.filter((e) => (e.capabilities || []).some((x) => x.category === c.id)).length,
  })),
]);

const capTotal = computed(() => engines.value.reduce((n, e) => n + (e.capabilities || []).length, 0));
const confirmedTotal = computed(
  () => engines.value.reduce((n, e) => n + (e.capabilities || []).filter((c) => c.confirmed || c.status === "confirmed").length, 0)
);
const confirmedOf = (engine: BackendEngine) => (engine.capabilities || []).filter((c) => c.confirmed || c.status === "confirmed").length;

const filteredEngines = computed(() => {
  const q = query.value.trim().toLowerCase();
  return engines.value.filter((e) => {
    const caps = e.capabilities || [];
    if (activeCat.value !== "all" && !caps.some((c) => c.category === activeCat.value)) return false;
    if (!q) return true;
    return [e.name, e.engineFamily, e.baseUrl, e.executablePath, e.configDir, e.notes, ...caps.map((c) => `${c.name} ${c.category} ${c.endpointPath}`)]
      .join(" ").toLowerCase().includes(q);
  });
});

/* ---------------------------------------------------------------- *
 * Probe telemetry
 * ---------------------------------------------------------------- */

const probes = reactive<Record<string, { ok: boolean; text: string; at: string }>>({});
const scanning = ref(false);
const probingAll = ref(false);
const probingId = ref("");

function applyReport(engine: BackendEngine, report: EngineProbeReport) {
  const results = report.capabilityResults || [];
  results.forEach((r, i) => {
    const target = (engine.capabilities || []).find((c) => c.id === r.capabilityId) || (engine.capabilities || [])[i];
    if (!target) return;
    target.status = (r.status || (r.confirmed ? "confirmed" : "failed")) as CapabilityStatus;
    target.confirmed = Boolean(r.confirmed) || target.status === "confirmed";
    target.evidence = r.evidence || r.error || `${r.httpStatus ? `HTTP ${r.httpStatus}` : ""}${r.latencyMs ? ` · ${r.latencyMs}ms` : ""}`;
    target.lastCheckedAt = r.checkedAt || stamp();
  });
  if (report.detectedVersion) engine.version = report.detectedVersion;
  const bits = report.online
    ? [`在线 HTTP ${report.healthStatus}`, `${report.latencyMs}ms`]
    : ["未连通", report.error || "端口无响应"];
  if ((report.discoveredModels || []).length) bits.push(`已发现 ${(report.discoveredModels || []).length} 模型`);
  bits.push(`确认 ${confirmedOf(engine)}/${(engine.capabilities || []).length}`);
  probes[engine.id] = { ok: Boolean(report.online), text: bits.join(" · "), at: stamp() };
  return report;
}

async function probeEngine(engine: BackendEngine) {
  if (probingId.value) return;
  probingId.value = engine.id;
  try {
    const next = clone(props.settings);
    const target = next.engines.find((e) => e.id === engine.id);
    if (!target) return;
    const report = await bridge.probeEngineAndCapabilities(target);
    applyReport(target, report);
    emit("saveSettings", next);
    emit("toast", report.online ? "success" : "warn", `${engine.name} 探测完成 · 能力确认 ${confirmedOf(target)}/${(target.capabilities || []).length}`);
  } catch (e) {
    probes[engine.id] = { ok: false, text: `探测异常 · ${String(e)}`, at: stamp() };
    emit("toast", "error", `${engine.name} 探测失败: ${String(e)}`);
  } finally {
    probingId.value = "";
  }
}

async function probeAll() {
  if (probingAll.value || probingId.value) return;
  probingAll.value = true;
  try {
    const next = clone(props.settings);
    const targets = next.engines.filter((e) => e.enabled);
    if (!targets.length) {
      emit("toast", "warn", "没有启用中的后端引擎");
      return;
    }
    let online = 0;
    await Promise.all(
      targets.map(async (target) => {
        try {
          const report = await bridge.probeEngineAndCapabilities(target);
          applyReport(target, report);
          if (report.online) online += 1;
        } catch (e) {
          probes[target.id] = { ok: false, text: `探测异常 · ${String(e)}`, at: stamp() };
        }
      })
    );
    emit("saveSettings", next);
    emit("toast", online ? "success" : "warn", `全部探测完成：${online}/${targets.length} 个引擎在线，状态与证据已写回配置`);
  } finally {
    probingAll.value = false;
  }
}

function mergeDiscovered(existing: BackendEngine, incoming: BackendEngine) {
  const keys: Array<keyof BackendEngine> = ["engineFamily", "executablePath", "wrapperScriptPath", "workingDir", "configDir", "baseUrl", "healthPath", "modelsPath", "defaultCheckEndpoint", "cmdTemplate"];
  keys.forEach((key) => {
    if (!existing[key] && incoming[key]) (existing as unknown as Record<string, unknown>)[key] = incoming[key];
  });
  if (incoming.version) existing.version = incoming.version;
  if (!Array.isArray(existing.capabilities)) existing.capabilities = [];
  const known = new Set(existing.capabilities.map((c) => c.id));
  (incoming.capabilities || []).forEach((c) => {
    if (!known.has(c.id)) existing.capabilities.push(clone(c));
  });
}

async function scanLocal() {
  if (scanning.value) return;
  scanning.value = true;
  try {
    const found = await bridge.discoverLocalEngines();
    if (!found.length) {
      emit("toast", "warn", "未在本机发现可识别的后端引擎");
      return;
    }
    const next = clone(props.settings);
    if (!Array.isArray(next.engines)) next.engines = [];
    let added = 0;
    let updated = 0;
    found.forEach((raw) => {
      const incoming = clone(raw);
      if (!Array.isArray(incoming.capabilities)) incoming.capabilities = [];
      const existing = next.engines.find(
        (e) =>
          (incoming.id && e.id === incoming.id) ||
          (incoming.baseUrl && e.baseUrl && e.baseUrl === incoming.baseUrl) ||
          (incoming.engineFamily && e.engineFamily.toLowerCase() === incoming.engineFamily.toLowerCase() && e.name === incoming.name)
      );
      if (existing) {
        mergeDiscovered(existing, incoming);
        updated += 1;
      } else {
        if (!incoming.id) incoming.id = uid("engine");
        if (!incoming.name) incoming.name = incoming.engineFamily || incoming.id;
        next.engines.push(incoming);
        added += 1;
      }
    });
    emit("saveSettings", next);
    emit("toast", "success", `扫描完成：新增 ${added} 个后端 · 补全 ${updated} 个（外部引擎与手工编辑保留不变）`);
  } catch (e) {
    emit("toast", "error", `扫描本机引擎失败: ${String(e)}`);
  } finally {
    scanning.value = false;
  }
}

/* ---------------------------------------------------------------- *
 * Add / edit engine drawer
 * ---------------------------------------------------------------- */

const draft = ref<BackendEngine>(blankEngine());

function openCreate() {
  editingId.value = "";
  draft.value = blankEngine();
  panelOpen.value = true;
}

function openEdit(engine: BackendEngine) {
  editingId.value = engine.id;
  const copy = clone(engine);
  if (!Array.isArray(copy.capabilities)) copy.capabilities = [];
  draft.value = copy;
  panelOpen.value = true;
}

function applyPreset(preset: EnginePreset) {
  const keepId = draft.value.id;
  draft.value = {
    ...blankEngine(),
    id: keepId,
    name: draft.value.name || `${preset.family || "自定义"} 后端`,
    engineFamily: preset.family,
    integrationMode: preset.mode,
    configStyle: preset.style,
    baseUrl: preset.baseUrl,
    healthPath: preset.healthPath,
    modelsPath: preset.modelsPath,
    executablePath: preset.executablePath || "",
    workingDir: preset.executablePath ? preset.executablePath.replace(/[\\/][^\\/]+$/, "") : "",
    configDir: draft.value.configDir,
    capabilities: preset.caps.map((c) => makeCap(c)),
  };
  emit("toast", "info", `已载入「${preset.label}」预置：${preset.hint}`);
}

function addCapRow() {
  draft.value.capabilities.push(makeCap("custom"));
}

function toggleCapRow(category: CapabilityCategory) {
  const idx = draft.value.capabilities.findIndex((c) => c.category === category);
  if (idx >= 0) draft.value.capabilities.splice(idx, 1);
  else draft.value.capabilities.push(makeCap(category));
}

async function pickFile(kind: "executable" | "wrapper") {
  const picked = await bridge.pickAnyFile(
    kind === "executable" ? "选择引擎可执行文件" : "选择包装脚本 / 入口文件",
    kind === "executable" ? ["exe", "bat", "cmd", "ps1"] : ["ps1", "bat", "cmd", "py", "sh", "js"]
  );
  if (!picked) return;
  if (kind === "executable") draft.value.executablePath = picked;
  else draft.value.wrapperScriptPath = picked;
}

async function pickDir() {
  const picked = await bridge.pickDirectory("选择引擎 JSON 配置目录");
  if (picked) draft.value.configDir = picked;
}

function saveDraft() {
  const payload = clone(draft.value);
  if (!payload.name.trim()) {
    emit("toast", "warn", "请填写引擎名称");
    return;
  }
  if (!payload.id) payload.id = uid("engine");
  payload.capabilities.forEach((c, i) => {
    if (!c.id) c.id = uid(c.category || `cap${i}`);
    if (!c.status) c.status = "unknown";
    c.confirmed = c.status === "confirmed";
  });
  const next = clone(props.settings);
  if (!Array.isArray(next.engines)) next.engines = [];
  const idx = next.engines.findIndex((e) => e.id === payload.id);
  if (idx >= 0) next.engines.splice(idx, 1, payload);
  else next.engines.push(payload);
  emit("saveSettings", next);
  panelOpen.value = false;
  emit("toast", "success", editingId.value ? `已更新后端「${payload.name}」` : `已接入后端「${payload.name}」`);
}

function removeEngine(engine: BackendEngine) {
  if (typeof window !== "undefined" && !window.confirm(`确认移除后端「${engine.name}」及其能力声明？`)) return;
  const next = clone(props.settings);
  next.engines = next.engines.filter((e) => e.id !== engine.id);
  emit("saveSettings", next);
  delete probes[engine.id];
  emit("toast", "info", `已移除后端「${engine.name}」`);
}

/* ---------------------------------------------------------------- *
 * Unified capability verification drawer
 * ---------------------------------------------------------------- */

type VerifyMethod = "GET" | "POST_JSON" | "POST_MULTIPART" | "WS" | "SCRIPT";
const VERIFY_METHODS: Array<{ id: VerifyMethod; label: string }> = [
  { id: "POST_JSON", label: "POST JSON" },
  { id: "POST_MULTIPART", label: "POST 文件上传" },
  { id: "WS", label: "WebSocket 握手" },
  { id: "GET", label: "GET 探针" },
  { id: "SCRIPT", label: "本地脚本执行" },
];

const verifyOpen = ref(false);
const verifyBusy = ref(false);
const verifyError = ref("");
const verifyResult = ref<CapabilityVerificationResult | null>(null);
const verify = reactive({
  engineId: "",
  capId: "",
  method: "POST_JSON" as VerifyMethod,
  url: "",
  payload: "",
  filePath: "",
  fileField: "file",
  scriptPath: "",
  timeoutSecs: 30,
});

const verifyEngine = computed(() => engines.value.find((e) => e.id === verify.engineId) || null);
const verifyCap = computed(() => verifyEngine.value?.capabilities?.find((c) => c.id === verify.capId) || null);
const audioSrc = computed(() =>
  verifyResult.value?.audioBase64 ? `data:${verifyResult.value.audioMime || "audio/wav"};base64,${verifyResult.value.audioBase64}` : ""
);

function starterPayload(category: string): string {
  const model = props.models[0]?.id || "local-model";
  const map: Record<string, unknown> = {
    text: { model, messages: [{ role: "user", content: "ping" }], max_tokens: 32, temperature: 0, stream: false },
    translate: { model, messages: [{ role: "system", content: "你是专业翻译引擎，仅输出译文。" }, { role: "user", content: "TensorPortal unifies every backend engine." }], temperature: 0 },
    vision: { model, messages: [{ role: "user", content: [{ type: "text", text: "描述这张图片" }, { type: "image_url", image_url: { url: "./probe.png" } }] }] },
    embedding: { model, input: ["TensorPortal capability probe"] },
    asr: { model, language: "zh", response_format: "json" },
    "asr-stream": { model, language: "zh", stream: true },
    tts: { model, input: "TensorPortal 语音合成能力确认", voice: "default", response_format: "wav" },
    image: { prompt: "tactile console ui, neon glass panels, 4k", steps: 20, width: 512, height: 512 },
    video: { prompt: "slow pan across glass panels, cinematic", seconds: 4, fps: 24 },
  };
  return JSON.stringify(map[category] ?? { ping: true }, null, 2);
}

function mapMethod(probeMethod: CapabilityProbeMethod): VerifyMethod {
  if (probeMethod === "WS") return "WS";
  if (probeMethod === "GET" || probeMethod === "OPTIONS" || probeMethod === "MODELS") return "GET";
  if (probeMethod === "CLI") return "SCRIPT";
  return "POST_JSON";
}

function openVerify(engine: BackendEngine, capability: EngineCapability) {
  verify.engineId = engine.id;
  verify.capId = capability.id;
  verify.method = mapMethod(capability.probeMethod);
  verify.url = joinUrl(engine.baseUrl, capability.endpointPath);
  verify.payload = starterPayload(capability.category);
  verify.filePath = "";
  verify.fileField = capability.category === "asr" || capability.category === "asr-stream" ? "file" : "image";
  verify.scriptPath = engine.wrapperScriptPath || engine.executablePath;
  verify.timeoutSecs = 30;
  verifyResult.value = null;
  verifyError.value = "";
  verifyOpen.value = true;
}

function useModel(modelId: string) {
  try {
    const parsed = JSON.parse(verify.payload || "{}") as Record<string, unknown>;
    parsed.model = modelId;
    verify.payload = JSON.stringify(parsed, null, 2);
  } catch {
    emit("toast", "warn", "当前 JSON Payload 不是合法 JSON，无法写入模型名");
  }
}

async function pickVerifyFile() {
  const picked = verify.method === "SCRIPT"
    ? await bridge.pickAnyFile("选择待执行脚本", ["ps1", "bat", "cmd", "py", "sh"])
    : await bridge.pickAnyFile("选择待上传的音频 / 图片 / 视频", ["wav", "mp3", "m4a", "flac", "ogg", "png", "jpg", "jpeg", "webp", "mp4", "mkv", "webm"]);
  if (picked) {
    if (verify.method === "SCRIPT") verify.scriptPath = picked;
    else verify.filePath = picked;
  }
}

async function runVerify() {
  if (!verify.url.trim() && verify.method !== "SCRIPT") {
    emit("toast", "warn", "请填写实测 URL");
    return;
  }
  verifyBusy.value = true;
  verifyError.value = "";
  try {
    let jsonBody: unknown = null;
    if (verify.method === "POST_JSON" || verify.method === "WS") {
      try {
        jsonBody = verify.payload.trim() ? JSON.parse(verify.payload) : null;
      } catch {
        emit("toast", "warn", "JSON Payload 解析失败，已按空载荷发送");
      }
    }
    verifyResult.value = await bridge.runCapabilityVerification({
      method: verify.method,
      url: verify.url.trim(),
      jsonBody,
      filePath: verify.method === "POST_MULTIPART" ? verify.filePath || undefined : undefined,
      fileField: verify.method === "POST_MULTIPART" ? verify.fileField : undefined,
      scriptPath: verify.method === "SCRIPT" ? verify.scriptPath || undefined : undefined,
      timeoutSecs: verify.timeoutSecs,
    });
    const res = verifyResult.value;
    emit("toast", res.ok ? "success" : "warn", res.ok ? `实测通过 · ${res.status} · ${res.latencyMs}ms` : `实测未通过 · ${res.error || "无响应"}`);
  } catch (e) {
    verifyResult.value = null;
    verifyError.value = String(e);
    emit("toast", "error", `实测异常: ${String(e)}`);
  } finally {
    verifyBusy.value = false;
  }
}

function confirmCapability() {
  const engineId = verify.engineId;
  const capId = verify.capId;
  const next = clone(props.settings);
  const target = next.engines.find((e) => e.id === engineId)?.capabilities?.find((c) => c.id === capId);
  if (!target) return;
  target.confirmed = true;
  target.status = "confirmed";
  const res = verifyResult.value;
  target.evidence = [res ? `实测 ${res.status} · ${res.latencyMs}ms` : "", (target.evidence || "").trim()].filter(Boolean).join(" | ");
  target.lastCheckedAt = stamp();
  emit("saveSettings", next);
  verifyOpen.value = false;
  emit("toast", "success", `能力「${target.name}」已标记为已确认`);
}

/* ---------------------------------------------------------------- *
 * CLI flags introspection modal
 * ---------------------------------------------------------------- */

const cliOpen = ref(false);
const cliBusy = ref(false);
const cliFilter = ref("");
const cliEngine = ref<BackendEngine | null>(null);
const cliResult = ref<EngineIntrospectionResult | null>(null);

const cliFlags = computed<CliFlagSpec[]>(() => {
  const flags = cliResult.value?.flags || [];
  const q = cliFilter.value.trim().toLowerCase();
  if (!q) return flags;
  return flags.filter((f) => [f.flag, f.shortFlag, f.valueHint, f.section, f.description].filter(Boolean).join(" ").toLowerCase().includes(q));
});

async function openCli(engine: BackendEngine) {
  cliEngine.value = engine;
  cliOpen.value = true;
  cliBusy.value = true;
  cliFilter.value = "";
  cliResult.value = null;
  try {
    cliResult.value = await bridge.introspectEngineCli(
      engine.executablePath,
      engine.wrapperScriptPath || undefined,
      engine.helpFlag || undefined,
      engine.versionFlag || undefined
    );
    if (!cliResult.value.ok) emit("toast", "warn", `CLI 内省未成功: ${cliResult.value.error || "无输出"}`);
  } catch (e) {
    emit("toast", "error", `CLI 内省失败: ${String(e)}`);
  } finally {
    cliBusy.value = false;
  }
}

function statusTone(capability: EngineCapability): string {
  if (capability.confirmed) return STATUS_META.confirmed.tone;
  return STATUS_META[capability.status || "unknown"]?.tone || "is-wait";
}

function statusGlyph(capability: EngineCapability): string {
  if (capability.confirmed) return STATUS_META.confirmed.glyph;
  return STATUS_META[capability.status || "unknown"]?.glyph || "?";
}
</script>

<template>
  <div class="view-root" style="gap: 12px">
    <!-- ── header toolbar ─────────────────────────────────────────── -->
    <div class="glass-card hub-head">
      <div class="row-between" style="gap: 10px; flex-wrap: wrap">
        <div>
          <div class="hub-title">后端引擎接入与能力确认中心</div>
          <div class="muted" style="font-size: 11.5px; margin-top: 3px">
            {{ settings.engines.length }} 个后端 · {{ confirmedTotal }}/{{ capTotal }} 项能力已确认 · 网关 {{ gatewayUrl }}
          </div>
        </div>
        <div class="row" style="gap: 6px; flex-wrap: wrap">
          <button class="tactile-btn btn-sm" :disabled="scanning" @click="scanLocal">
            <Radar :size="13" /><span>{{ scanning ? "正在扫描..." : "扫描本机引擎" }}</span>
          </button>
          <button class="tactile-btn btn-sm" :disabled="probingAll || !!probingId" @click="probeAll">
            <RefreshCw :size="13" /><span>{{ probingAll ? "正在探测..." : "全部探测确认" }}</span>
          </button>
          <button class="tactile-btn btn-sm is-primary" @click="openCreate">
            <Plus :size="13" /><span>接入新后端</span>
          </button>
        </div>
      </div>
      <div class="row" style="gap: 5px; flex-wrap: wrap; margin-top: 10px">
        <button
          v-for="chip in categoryChips"
          :key="chip.id"
          class="filter-chip"
          :class="{ 'is-active': activeCat === chip.id }"
          @click="activeCat = chip.id"
        >
          {{ chip.label }} · {{ chip.count }}
        </button>
        <input v-model="query" class="input-box" style="max-width: 220px; margin-left: auto" placeholder="搜索引擎 / 能力 / 端点" />
      </div>
    </div>

    <!-- ── engine cards grid ─────────────────────────────────────── -->
    <div class="grid-2 scroll-y" style="gap: 10px; align-content: start">
      <div v-for="eng in filteredEngines" :key="eng.id" class="glass-card eng-card">
        <div class="row-between" style="gap: 8px; flex-wrap: wrap">
          <div class="row" style="gap: 7px">
            <span class="live-dot" :class="{ 'is-on': probes[eng.id]?.ok, 'is-off': probes[eng.id] && !probes[eng.id]?.ok }"></span>
            <div style="font-weight: 700; font-size: 13.5px">{{ eng.name }}</div>
            <span class="tag" v-if="eng.engineFamily">{{ eng.engineFamily }}</span>
            <span class="tag is-selfquant" v-if="eng.version">{{ eng.version }}</span>
          </div>
          <span class="pill" :class="eng.integrationMode === 'managed-process' ? 'pill-accent' : 'pill-muted'">
            {{ eng.integrationMode === "managed-process" ? "本地进程" : "外部端口" }}
          </span>
        </div>

        <div class="oled-screen" style="margin-top: 8px">
          <div>{{ joinUrl(eng.baseUrl, eng.modelsPath) || "未配置端点" }}</div>
          <div class="muted">{{ eng.executablePath || eng.configDir || "—" }}</div>
          <div style="margin-top: 4px">{{ probes[eng.id]?.text || "待探测 · 尚未执行协议确认" }}</div>
        </div>

        <div class="cap-row" style="margin-top: 8px">
          <button
            v-for="c in eng.capabilities || []"
            :key="c.id"
            class="cap-pill"
            :class="statusTone(c)"
            :title="c.evidence || c.endpointPath || '点击进行统一能力实测'"
            @click="openVerify(eng, c)"
          >
            <span class="cap-glyph">{{ statusGlyph(c) }}</span>
            <span>{{ c.name }}</span>
            <span class="cap-cat">{{ c.category }}</span>
          </button>
          <span v-if="!(eng.capabilities || []).length" class="muted" style="font-size: 11.5px">尚未声明能力，点击「编辑」补充</span>
        </div>

        <div class="row engine-actions" style="margin-top: 9px">
          <button class="tactile-btn btn-sm" :disabled="probingId === eng.id" @click="probeEngine(eng)">
            <Activity :size="12" /><span>探测确认</span>
          </button>
          <button class="tactile-btn btn-sm" :disabled="!(eng.capabilities || []).length" @click="openVerify(eng, eng.capabilities[0])">
            <Play :size="12" /><span>实测验证</span>
          </button>
          <button v-if="eng.executablePath" class="tactile-btn btn-sm" @click="openCli(eng)">
            <Terminal :size="12" /><span>CLI 参数</span>
          </button>
          <button class="tactile-btn btn-sm" @click="emit('createModelForEngine', eng)">
            <Server :size="12" /><span>添加模型卡</span>
          </button>
          <button class="tactile-btn btn-sm" @click="openEdit(eng)"><Pencil :size="12" /><span>编辑</span></button>
          <button class="tactile-btn btn-sm btn-danger" @click="removeEngine(eng)"><Trash2 :size="12" /><span>移除</span></button>
        </div>
      </div>

      <div v-if="!filteredEngines.length" class="glass-card" style="padding: 22px; text-align: center">
        <div style="font-weight: 700; font-size: 13.5px">当前筛选下没有匹配的后端引擎</div>
        <div class="muted" style="font-size: 11.5px; margin-top: 4px">试试「扫描本机引擎」，或点击「接入新后端」登记一个端口。</div>
      </div>
    </div>

    <!-- ── add / edit engine drawer ───────────────────────────────── -->
    <div v-if="panelOpen" class="hub-overlay" @click.self="panelOpen = false">
      <div class="glass-card hub-drawer">
        <div class="row-between">
          <div>
            <div class="hub-title">{{ editingId ? "编辑后端引擎" : "接入新后端引擎" }}</div>
            <div class="muted" style="font-size: 11.5px">预置模板仅填充初始值，所有字段均可自由改写</div>
          </div>
          <button class="icon-x" @click="panelOpen = false"><X :size="15" /></button>
        </div>

        <div class="preset-row">
          <button v-for="p in PRESETS" :key="p.id" class="chip-btn" :title="p.hint" @click="applyPreset(p)">{{ p.label }}</button>
        </div>

        <div class="scroll-y" style="display: flex; flex-direction: column; gap: 10px">
          <div class="grid-2">
            <div><div class="field-label">引擎名称</div><input v-model="draft.name" class="input-box" placeholder="NInfer 推理后端" /></div>
            <div><div class="field-label">引擎家族 (engineFamily)</div><input v-model="draft.engineFamily" class="input-box" placeholder="NInfer / Strata / llama.cpp" /></div>
            <div><div class="field-label">版本 (留空或自动识别)</div><input v-model="draft.version" class="input-box" placeholder="自动识别" /></div>
            <div>
              <div class="field-label">接入方式</div>
              <select v-model="draft.integrationMode" class="select-box">
                <option value="managed-process">managed-process · 受管本地进程</option>
                <option value="external-port">external-port · 外部常驻端口</option>
              </select>
            </div>
            <div>
              <div class="field-label">配置形式</div>
              <select v-model="draft.configStyle" class="select-box">
                <option value="json-config">json-config · 配置文件</option>
                <option value="cli-args">cli-args · 命令行参数</option>
                <option value="external-api">external-api · 外部接口</option>
              </select>
            </div>
            <div><div class="field-label">Base URL</div><input v-model="draft.baseUrl" class="input-box" placeholder="http://127.0.0.1:18204" /></div>
            <div><div class="field-label">健康路径</div><input v-model="draft.healthPath" class="input-box" placeholder="/health" /></div>
            <div><div class="field-label">模型列表路径</div><input v-model="draft.modelsPath" class="input-box" placeholder="/v1/models" /></div>
            <div>
              <div class="field-label">可执行文件</div>
              <div class="row">
                <input v-model="draft.executablePath" class="input-box" placeholder="runtime\\engine\\server.exe" />
                <button class="tactile-btn btn-sm" @click="pickFile('executable')"><FolderOpen :size="12" /></button>
              </div>
            </div>
            <div>
              <div class="field-label">包装脚本</div>
              <div class="row">
                <input v-model="draft.wrapperScriptPath" class="input-box" placeholder="start.ps1 / launch.sh" />
                <button class="tactile-btn btn-sm" @click="pickFile('wrapper')"><FolderOpen :size="12" /></button>
              </div>
            </div>
            <div>
              <div class="field-label">JSON 配置目录</div>
              <div class="row">
                <input v-model="draft.configDir" class="input-box" placeholder="configs\\ninfer" />
                <button class="tactile-btn btn-sm" @click="pickDir"><FolderOpen :size="12" /></button>
              </div>
            </div>
            <div><div class="field-label">备注</div><input v-model="draft.notes" class="input-box" placeholder="接入说明 / 特殊参数" /></div>
          </div>

          <div>
            <div class="row-between" style="margin-bottom: 6px">
              <div class="sub-label" style="margin: 0">能力声明与确认方式</div>
              <div class="row" style="gap: 5px">
                <button v-for="c in CATEGORIES" :key="c.id" class="chip-btn" :class="{ active: draft.capabilities.some((x) => x.category === c.id) }" @click="toggleCapRow(c.id)">
                  {{ c.zh }}
                </button>
                <button class="tactile-btn btn-sm" @click="addCapRow"><Plus :size="12" /><span>自定义</span></button>
              </div>
            </div>
            <div class="cap-editor-list">
              <div v-for="(c, i) in draft.capabilities" :key="c.id" class="cap-editor-row">
                <div class="grid-2">
                  <input v-model="c.name" class="input-box" placeholder="能力名称" />
                  <select v-model="c.category" class="select-box">
                    <option v-for="cat in CATEGORIES" :key="cat.id" :value="cat.id">{{ cat.zh }} · {{ cat.id }}</option>
                  </select>
                  <input v-model="c.endpointPath" class="input-box" placeholder="/v1/chat/completions" />
                  <div class="row">
                    <select v-model="c.probeMethod" class="select-box" style="width: 108px; flex-shrink: 0">
                      <option v-for="m in PROBE_METHODS" :key="m" :value="m">{{ m }}</option>
                    </select>
                    <input v-model="c.probePayload" class="input-box" placeholder="期望命中字段 (choices / text / audio)" />
                    <button class="tactile-btn btn-sm btn-danger" @click="draft.capabilities.splice(i, 1)"><Trash2 :size="12" /></button>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>

        <div class="row" style="justify-content: flex-end">
          <button class="tactile-btn" @click="panelOpen = false">取消</button>
          <button class="tactile-btn is-primary" @click="saveDraft">{{ editingId ? "保存修改" : "接入后端" }}</button>
        </div>
      </div>
    </div>

    <!-- ── unified capability verification modal ──────────────────── -->
    <div v-if="verifyOpen && verifyEngine && verifyCap" class="hub-overlay is-center" @click.self="verifyOpen = false">
      <div class="glass-card hub-modal">
        <div class="row-between">
          <div>
            <div class="hub-title">统一能力实测 · {{ verifyCap.name }}</div>
            <div class="muted" style="font-size: 11.5px">{{ verifyEngine.name }} · {{ verifyCap.category }} · 网关 {{ gatewayUrl }}</div>
          </div>
          <button class="icon-x" @click="verifyOpen = false"><X :size="15" /></button>
        </div>

        <div class="grid-2">
          <div>
            <div class="field-label">实测协议</div>
            <select v-model="verify.method" class="select-box">
              <option v-for="m in VERIFY_METHODS" :key="m.id" :value="m.id">{{ m.label }}</option>
            </select>
          </div>
          <div>
            <div class="field-label">请求 URL</div>
            <input v-model="verify.url" class="input-box" :disabled="verify.method === 'SCRIPT'" placeholder="http://127.0.0.1:18204/v1/chat/completions" />
          </div>
          <div v-if="verify.method === 'POST_MULTIPART'">
            <div class="field-label">本地音视频 / 图片文件</div>
            <div class="row">
              <input v-model="verify.filePath" class="input-box" placeholder="选择文件用于 multipart 上传" />
              <button class="tactile-btn btn-sm" @click="pickVerifyFile"><FolderOpen :size="12" /></button>
            </div>
          </div>
          <div v-if="verify.method === 'SCRIPT'">
            <div class="field-label">本地脚本路径</div>
            <div class="row">
              <input v-model="verify.scriptPath" class="input-box" placeholder="engine wrapper script" />
              <button class="tactile-btn btn-sm" @click="pickVerifyFile"><FolderOpen :size="12" /></button>
            </div>
          </div>
          <div>
            <div class="field-label">超时 (秒)</div>
            <input v-model.number="verify.timeoutSecs" type="number" min="1" max="600" class="input-box" />
          </div>
          <div v-if="verify.method === 'POST_MULTIPART'">
            <div class="field-label">上传字段名</div>
            <input v-model="verify.fileField" class="input-box" placeholder="file / image / audio" />
          </div>
        </div>

        <div v-if="verify.method === 'POST_JSON' || verify.method === 'WS'">
          <div class="row-between" style="margin-bottom: 5px">
            <div class="field-label" style="margin: 0">JSON Payload（按能力类型自动生成起始模板）</div>
            <select class="select-box" style="width: 200px" @change="useModel(($event.target as HTMLSelectElement).value)">
              <option value="">套用模型…</option>
              <option v-for="m in models" :key="m.id" :value="m.id">{{ m.name }}</option>
            </select>
          </div>
          <textarea v-model="verify.payload" rows="9" class="textarea-box selectable" spellcheck="false"></textarea>
        </div>

        <div class="row">
          <button class="tactile-btn is-primary" :disabled="verifyBusy" @click="runVerify">
            <Play :size="13" /><span>{{ verifyBusy ? "正在实测..." : "执行能力实测" }}</span>
          </button>
          <span class="muted" style="font-size: 11.5px">探测方式 {{ verifyCap.probeMethod }} · 期望命中 {{ verifyCap.probePayload || "—" }}</span>
        </div>

        <div v-if="verifyError" class="oled-screen" style="color: var(--danger)">{{ verifyError }}</div>
        <div v-if="verifyResult" class="verify-result">
          <div class="row" style="gap: 8px; flex-wrap: wrap">
            <span class="pill" :class="verifyResult.ok ? 'pill-ok' : 'pill-muted'">{{ verifyResult.ok ? "实测通过" : "实测未通过" }}</span>
            <span class="tag">{{ verifyResult.protocol }} · HTTP {{ verifyResult.status }} · {{ verifyResult.latencyMs }}ms</span>
            <span class="tag" v-if="verifyResult.contentType">{{ verifyResult.contentType }}</span>
          </div>
          <audio v-if="audioSrc" controls :src="audioSrc" style="width: 100%"></audio>
          <pre v-if="verifyResult.textOutput" class="oled-screen selectable" style="max-height: 180px; overflow: auto; white-space: pre-wrap">{{ verifyResult.textOutput }}</pre>
          <pre v-if="verifyResult.rawJson" class="oled-screen selectable" style="max-height: 180px; overflow: auto; white-space: pre-wrap">{{ JSON.stringify(verifyResult.rawJson, null, 2) }}</pre>
          <div v-if="verifyResult.error" class="muted" style="font-size: 11.5px">{{ verifyResult.error }}</div>
          <div class="row" style="justify-content: flex-end">
            <button class="tactile-btn btn-sm is-primary" :disabled="!verifyResult.ok" @click="confirmCapability">
              <CheckCircle2 :size="13" /><span>确认能力可用</span>
            </button>
          </div>
        </div>
      </div>
    </div>

    <!-- ── CLI flags introspection modal ─────────────────────────── -->
    <div v-if="cliOpen && cliEngine" class="hub-overlay is-center" @click.self="cliOpen = false">
      <div class="glass-card hub-modal">
        <div class="row-between">
          <div>
            <div class="hub-title">CLI 参数内省 · {{ cliEngine.name }}</div>
            <div class="muted" style="font-size: 11.5px">{{ cliEngine.executablePath }}</div>
          </div>
          <button class="icon-x" @click="cliOpen = false"><X :size="15" /></button>
        </div>
        <div class="row" style="gap: 8px">
          <div class="oled-screen" style="flex: 1; min-width: 0">{{ cliBusy ? "正在执行 --help / --version ..." : cliResult?.versionText || "未获取到版本信息" }}</div>
          <div class="row" style="min-width: 240px">
            <input v-model="cliFilter" class="input-box" placeholder="过滤参数 / 说明" />
            <Search :size="14" style="color: var(--muted)" />
          </div>
        </div>
        <div class="scroll-y" style="max-height: 52vh">
          <table class="flag-table">
            <thead><tr><th>参数</th><th>取值</th><th>说明</th></tr></thead>
            <tbody>
              <tr v-for="(f, i) in cliFlags" :key="`${f.flag}-${i}`">
                <td><code>{{ f.flag }}</code><span v-if="f.shortFlag" class="muted"> / {{ f.shortFlag }}</span></td>
                <td>
                  <span v-if="f.valueHint" class="tag">{{ f.valueHint }}</span>
                  <span v-if="f.choices.length" class="muted"> {{ f.choices.join(" | ") }}</span>
                  <span v-if="f.defaultValue" class="muted"> · 默认 {{ f.defaultValue }}</span>
                </td>
                <td>{{ f.description }}</td>
              </tr>
              <tr v-if="!cliFlags.length"><td colspan="3" class="muted">{{ cliBusy ? "加载中..." : "没有匹配的命令行参数" }}</td></tr>
            </tbody>
          </table>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.hub-head {
  padding: 13px 15px;
}

.hub-title {
  font-size: 15px;
  font-weight: 700;
}

.eng-card {
  padding: 13px 14px;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.live-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: var(--muted);
  box-shadow: 0 0 0 2px var(--panel-recess);
  flex-shrink: 0;
}

.live-dot.is-on {
  background: var(--ok);
  box-shadow: 0 0 8px var(--ok-soft);
}

.live-dot.is-off {
  background: var(--danger);
}

.cap-row {
  display: flex;
  flex-wrap: wrap;
  gap: 5px;
}

.cap-pill {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 3px 8px;
  border-radius: 999px;
  font-size: 11px;
  font-family: var(--font-mono);
  border: 1px solid var(--panel-border);
  background: var(--panel-recess);
  color: var(--muted);
  cursor: pointer;
  transition: all var(--dur-fast) var(--ease-out);
}

.cap-pill:hover {
  border-color: var(--accent-border);
}

.cap-pill.is-ok {
  color: var(--ok);
  border-color: rgba(16, 185, 129, 0.38);
  background: var(--ok-soft);
}

.cap-pill.is-wait {
  color: var(--muted);
}

.cap-pill.is-bad {
  color: var(--danger);
  border-color: rgba(239, 68, 68, 0.38);
  background: var(--danger-soft);
}

.cap-pill.is-gold {
  color: var(--warn);
  border-color: rgba(245, 158, 11, 0.38);
  background: var(--warn-soft);
}

.cap-glyph {
  font-weight: 700;
}

.cap-cat {
  font-size: 9.5px;
  opacity: 0.72;
}

.engine-actions {
  flex-wrap: wrap;
  gap: 6px;
}

.field-label {
  font-size: 11.5px;
  color: var(--muted);
  margin-bottom: 5px;
}

.sub-label {
  font-size: 12px;
  font-weight: 600;
  color: var(--muted);
}

.preset-row {
  display: flex;
  flex-wrap: wrap;
  gap: 5px;
}

.cap-editor-list {
  display: flex;
  flex-direction: column;
  gap: 9px;
}

.cap-editor-row {
  padding: 10px;
  border-radius: calc(var(--panel-radius) - 2px);
  border: 1px dashed var(--panel-border);
  background: var(--panel-recess);
}

.verify-result {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.flag-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 11.5px;
}

.flag-table th {
  text-align: left;
  padding: 6px 8px;
  font-size: 11px;
  color: var(--muted);
  border-bottom: 1px solid var(--panel-border);
  position: sticky;
  top: 0;
  background: var(--panel-bg);
}

.flag-table td {
  padding: 6px 8px;
  border-bottom: 1px solid var(--panel-border);
  vertical-align: top;
  line-height: 1.5;
}

.hub-overlay {
  position: fixed;
  inset: 0;
  z-index: 70;
  display: flex;
  justify-content: flex-end;
  background: rgba(4, 7, 12, 0.55);
  backdrop-filter: blur(6px);
  padding: 12px;
}

.hub-overlay.is-center {
  justify-content: center;
  align-items: center;
}

.hub-drawer {
  width: min(820px, 100%);
  max-height: 100%;
  overflow: hidden;
  padding: 16px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.hub-modal {
  width: min(900px, 100%);
  max-height: 92vh;
  overflow-y: auto;
  padding: 16px;
  display: flex;
  flex-direction: column;
  gap: 11px;
}

.icon-x {
  appearance: none;
  background: transparent;
  border: none;
  color: var(--muted);
  cursor: pointer;
  padding: 0 2px;
  line-height: 1;
}

.icon-x:hover {
  color: var(--accent);
}
</style>
