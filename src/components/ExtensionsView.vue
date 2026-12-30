<script setup lang="ts">
import { computed, reactive, ref } from "vue";
import {
  Activity,
  CheckCircle2,
  FolderOpen,
  Pencil,
  Play,
  Plus,
  Power,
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
  UnifiedEngineInfo,
} from "../types";

const props = defineProps<{
  engines: UnifiedEngineInfo[];
  models: ModelEntry[];
  gatewayUrl: string;
}>();

const emit = defineEmits<{
  (e: "enginesUpdated", next: UnifiedEngineInfo[]): void;
  (e: "createModelForEngine", engine: UnifiedEngineInfo): void;
  (e: "openModel", modelId: string): void;
  (e: "toast", kind: "info" | "success" | "warn" | "error", text: string): void;
}>();

/* ---------------------------------------------------------------- *
 * Static capability tables & generic engine starter templates
 * (All engine definitions live declaratively in engines.yaml + runtime/)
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

interface ExternalPreset {
  id: string;
  label: string;
  hint: string;
  family: string;
  baseUrl: string;
  healthPath: string;
  modelsPath: string;
  caps: CapabilityCategory[];
}

const EXTERNAL_PRESETS: ExternalPreset[] = [
  { id: "comfyui", label: "ComfyUI", hint: "外部端口 · /prompt 工作流派发", family: "ComfyUI", baseUrl: "http://127.0.0.1:8188", healthPath: "/system_stats", modelsPath: "/object_info", caps: ["image", "video", "custom"] },
  { id: "ollama", label: "Ollama", hint: "外部端口 · /api/tags 原生端点", family: "Ollama", baseUrl: "http://127.0.0.1:11434", healthPath: "/api/tags", modelsPath: "/api/tags", caps: ["text", "embedding"] },
  { id: "lmstudio", label: "LM Studio", hint: "外部端口 · OpenAI 兼容端点", family: "LM Studio", baseUrl: "http://127.0.0.1:1234", healthPath: "/v1/models", modelsPath: "/v1/models", caps: ["text", "vision", "embedding"] },
  { id: "sglang", label: "SGLang", hint: "外部端口 · RadixAttention 服务", family: "SGLang", baseUrl: "http://127.0.0.1:30000", healthPath: "/health", modelsPath: "/v1/models", caps: ["text", "embedding"] },
  { id: "freevideo", label: "FreeVideo", hint: "外部端口 · 文/图生视频", family: "FreeVideo", baseUrl: "http://127.0.0.1:8090", healthPath: "/health", modelsPath: "/v1/models", caps: ["video", "image"] },
  { id: "custom", label: "自定义外部端口", hint: "空白外部 HTTP/WS 端口模板", family: "Custom", baseUrl: "http://127.0.0.1:8000", healthPath: "/health", modelsPath: "/v1/models", caps: [] },
];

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

function blankEngine(mode: "managed-process" | "external-port" = "managed-process"): BackendEngine {
  if (mode === "external-port") {
    return {
      id: "",
      name: "",
      engineFamily: "Custom",
      version: "",
      integrationMode: "external-port",
      configStyle: "external-api",
      executablePath: "",
      wrapperScriptPath: "",
      workingDir: "",
      configDir: "",
      baseUrl: "http://127.0.0.1:8000",
      healthPath: "/health",
      modelsPath: "/v1/models",
      helpFlag: "--help",
      versionFlag: "--version",
      defaultCheckEndpoint: "/v1/models",
      cmdTemplate: "",
      envDefaults: {},
      capabilities: [],
      enabled: true,
      notes: "",
    };
  }
  return {
    id: "",
    name: "",
    engineFamily: "Custom",
    version: "",
    integrationMode: "managed-process",
    configStyle: "cli-args",
    discovery: {
      dirGlob: "",
      exeCandidates: [],
      wrapperCandidates: [],
      configDir: "",
      versionParts: [{ kind: "exe-cli", optional: true }],
    },
    executablePath: "",
    wrapperScriptPath: "",
    workingDir: "",
    configDir: "",
    baseUrl: "",
    healthPath: "/health",
    modelsPath: "/v1/models",
    helpFlag: "--help",
    versionFlag: "--version",
    defaultCheckEndpoint: "/health",
    cmdTemplate: '"{exe}" --host {host} --port {port}',
    envDefaults: {},
    capabilities: [makeCap("text")],
    enabled: true,
    notes: "",
  };
}

/* ---------------------------------------------------------------- *
 * Derived registry views
 * ---------------------------------------------------------------- */

const activeCat = ref<CapabilityCategory | "all">("all");
const query = ref("");
const panelOpen = ref(false);
const editingSource = ref<"registry" | "auto-scanned" | "new">("new");
const editingId = ref("");

const categoryChips = computed(() => [
  { id: "all" as const, label: "全部", count: props.engines.length },
  ...CATEGORIES.map((c) => ({
    id: c.id,
    label: c.zh,
    count: props.engines.filter((e) => (e.capabilities || []).some((x) => x.category === c.id)).length,
  })),
]);

const registryCount = computed(() => props.engines.filter((e) => e.source === "registry").length);
const autoScannedCount = computed(() => props.engines.filter((e) => e.source === "auto-scanned").length);
const capTotal = computed(() => props.engines.reduce((n, e) => n + (e.capabilities || []).length, 0));
const confirmedTotal = computed(
  () => props.engines.reduce((n, e) => n + (e.capabilities || []).filter((c) => c.confirmed || c.status === "confirmed").length, 0)
);
const confirmedOf = (engine: BackendEngine) =>
  (engine.capabilities || []).filter((c) => c.confirmed || c.status === "confirmed").length;

const filteredEngines = computed(() => {
  const q = query.value.trim().toLowerCase();
  return props.engines.filter((e) => {
    const caps = e.capabilities || [];
    if (activeCat.value !== "all" && !caps.some((c) => c.category === activeCat.value)) return false;
    if (!q) return true;
    return [
      e.id,
      e.name,
      e.engineFamily,
      e.version,
      e.baseUrl,
      e.executablePath,
      e.notes,
      ...(e.boundModels || []),
      ...caps.map((c) => `${c.name} ${c.category} ${c.endpointPath}`),
    ]
      .join(" ")
      .toLowerCase()
      .includes(q);
  });
});

function healthLabel(eng: UnifiedEngineInfo): string {
  if (eng.status === "disabled") return "已停用";
  if (eng.status === "binary_missing") return "二进制缺失";
  return "就绪";
}

/* ---------------------------------------------------------------- *
 * Live refresh, enable/disable toggle, and protocol probing
 * ---------------------------------------------------------------- */

const probes = reactive<Record<string, { ok: boolean; text: string; at: string }>>({});
const refreshing = ref(false);
const probingAll = ref(false);
const probingId = ref("");
const togglingId = ref("");

async function refreshFromDisk() {
  if (refreshing.value) return;
  refreshing.value = true;
  try {
    const fresh = await bridge.listUnifiedEngines();
    emit("enginesUpdated", fresh);
    emit(
      "toast",
      "success",
      `已按 engines.yaml 与磁盘实时刷新：共 ${fresh.length} 个引擎（已登记 ${fresh.filter((e) => e.source === "registry").length} · 自动扫描 ${fresh.filter((e) => e.source === "auto-scanned").length}）`
    );
  } catch (e) {
    emit("toast", "error", `刷新引擎注册表失败: ${String(e)}`);
  } finally {
    refreshing.value = false;
  }
}

async function toggleEnabled(eng: UnifiedEngineInfo) {
  if (togglingId.value) return;
  togglingId.value = eng.id;
  try {
    const nextEnabled = !eng.enabled;
    const fresh = await bridge.setEngineEnabled(eng.id, nextEnabled);
    emit("enginesUpdated", fresh);
    emit(
      "toast",
      nextEnabled ? "success" : "warn",
      nextEnabled
        ? `已启用后端「${eng.name}」`
        : `已停用后端「${eng.name}」（其绑定的 ${eng.boundModels.length} 个模型将被网关门禁拒绝启动）`
    );
  } catch (e) {
    emit("toast", "error", `切换引擎状态失败: ${String(e)}`);
  } finally {
    togglingId.value = "";
  }
}

function applyReportToCaps(engine: UnifiedEngineInfo, report: EngineProbeReport): EngineCapability[] {
  const caps = clone(engine.capabilities || []);
  const results = report.capabilityResults || [];
  results.forEach((r, i) => {
    const target = caps.find((c) => c.id === r.capabilityId) || caps[i];
    if (!target) return;
    target.status = (r.status || (r.confirmed ? "confirmed" : "failed")) as CapabilityStatus;
    target.confirmed = Boolean(r.confirmed) || target.status === "confirmed";
    target.evidence = r.evidence || r.error || `${r.httpStatus ? `HTTP ${r.httpStatus}` : ""}${r.latencyMs ? ` · ${r.latencyMs}ms` : ""}`;
    target.lastCheckedAt = r.checkedAt || stamp();
  });
  const bits = report.online
    ? [`在线 HTTP ${report.healthStatus}`, `${report.latencyMs}ms`]
    : ["未连通", report.error || "端口无响应"];
  if ((report.discoveredModels || []).length) bits.push(`发现 ${report.discoveredModels.length} 模型`);
  bits.push(`确认 ${caps.filter((c) => c.confirmed || c.status === "confirmed").length}/${caps.length}`);
  probes[engine.id] = { ok: Boolean(report.online), text: bits.join(" · "), at: stamp() };
  return caps;
}

async function probeEngine(engine: UnifiedEngineInfo) {
  if (probingId.value) return;
  probingId.value = engine.id;
  try {
    const report = await bridge.probeEngineAndCapabilities(engine);
    const updatedCaps = applyReportToCaps(engine, report);
    const fresh = await bridge.saveEngineCapabilities(engine.id, updatedCaps);
    emit("enginesUpdated", fresh);
    emit(
      "toast",
      report.online ? "success" : "warn",
      `${engine.name} 探测完成 · 能力确认 ${updatedCaps.filter((c) => c.confirmed).length}/${updatedCaps.length}`
    );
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
    const targets = props.engines.filter((e) => e.enabled);
    if (!targets.length) {
      emit("toast", "warn", "没有启用中的后端引擎");
      return;
    }
    let online = 0;
    let latest: UnifiedEngineInfo[] = props.engines;
    for (const target of targets) {
      try {
        const report = await bridge.probeEngineAndCapabilities(target);
        const updatedCaps = applyReportToCaps(target, report);
        latest = await bridge.saveEngineCapabilities(target.id, updatedCaps);
        if (report.online) online += 1;
      } catch (e) {
        probes[target.id] = { ok: false, text: `探测异常 · ${String(e)}`, at: stamp() };
      }
    }
    emit("enginesUpdated", latest);
    emit("toast", online ? "success" : "warn", `全部探测完成：${online}/${targets.length} 个引擎在线，探测证据已保存`);
  } finally {
    probingAll.value = false;
  }
}

/* ---------------------------------------------------------------- *
 * Unified engine CRUD drawer (managed-process & external-port -> engines.yaml)
 * ---------------------------------------------------------------- */

const draft = ref<BackendEngine>(blankEngine("managed-process"));
const discForm = reactive({
  dirGlob: "",
  exeCandidatesText: "",
  wrapperCandidatesText: "",
  configDir: "",
});

function splitCandidates(raw: string): string[] {
  return raw
    .split(/[\r\n,]+/)
    .map((s) => s.trim())
    .filter(Boolean);
}

function hydrateDiscoveryForm(eng: BackendEngine) {
  const d = eng.discovery;
  discForm.dirGlob = d?.dirGlob || "";
  discForm.exeCandidatesText = (d?.exeCandidates || []).join(", ");
  discForm.wrapperCandidatesText = (d?.wrapperCandidates || []).join(", ");
  discForm.configDir = d?.configDir || "";
}

function openCreateEngine() {
  editingId.value = "";
  editingSource.value = "new";
  draft.value = blankEngine("managed-process");
  hydrateDiscoveryForm(draft.value);
  panelOpen.value = true;
}

function openEdit(engine: UnifiedEngineInfo) {
  editingId.value = engine.source === "registry" ? engine.id : "";
  editingSource.value = engine.source;
  const copy = clone(engine);
  if (!Array.isArray(copy.capabilities)) copy.capabilities = [];
  draft.value = copy;
  hydrateDiscoveryForm(copy);
  panelOpen.value = true;
}

function switchDraftMode(mode: "managed-process" | "external-port") {
  if (draft.value.integrationMode === mode) return;
  draft.value.integrationMode = mode;
  if (mode === "external-port") {
    if (draft.value.configStyle === "cli-args") draft.value.configStyle = "external-api";
    if (!draft.value.baseUrl) draft.value.baseUrl = "http://127.0.0.1:8000";
    if (!draft.value.defaultCheckEndpoint) draft.value.defaultCheckEndpoint = "/v1/models";
  } else {
    if (draft.value.configStyle === "external-api") draft.value.configStyle = "cli-args";
    if (!draft.value.cmdTemplate) draft.value.cmdTemplate = '"{exe}" --host {host} --port {port}';
    if (!draft.value.defaultCheckEndpoint) draft.value.defaultCheckEndpoint = "/health";
  }
}

function applyExternalPreset(preset: ExternalPreset) {
  draft.value = {
    ...blankEngine("external-port"),
    id: draft.value.id || preset.id,
    name: draft.value.name || `${preset.label} 外部后端`,
    engineFamily: preset.family,
    baseUrl: preset.baseUrl,
    healthPath: preset.healthPath,
    modelsPath: preset.modelsPath,
    capabilities: preset.caps.map((c) => makeCap(c)),
  };
  hydrateDiscoveryForm(draft.value);
  emit("toast", "info", `已载入外部模板「${preset.label}」`);
}

async function pickManagedExe() {
  const picked = await bridge.pickAnyFile("选择引擎可执行文件", ["exe", "bat", "cmd", "ps1"]);
  if (picked) {
    draft.value.executablePath = picked;
    discForm.dirGlob = "";
  }
}

function addCapRow() {
  draft.value.capabilities.push(makeCap("custom"));
}

function toggleCapRow(category: CapabilityCategory) {
  const idx = draft.value.capabilities.findIndex((c) => c.category === category);
  if (idx >= 0) draft.value.capabilities.splice(idx, 1);
  else draft.value.capabilities.push(makeCap(category));
}

async function saveDraft() {
  const payload = clone(draft.value);
  payload.id = payload.id.trim().toLowerCase();
  if (!payload.id) {
    emit("toast", "warn", "请填写引擎 ID（字母/数字/-/_/.）");
    return;
  }
  if (!payload.name.trim()) {
    emit("toast", "warn", "请填写引擎名称");
    return;
  }

  payload.capabilities.forEach((c, i) => {
    if (!c.id) c.id = uid(c.category || `cap${i}`);
    if (!c.status) c.status = "unknown";
    c.confirmed = c.status === "confirmed";
  });

  const dirGlob = discForm.dirGlob.trim();
  const exeCandidates = splitCandidates(discForm.exeCandidatesText);
  const wrapperCandidates = splitCandidates(discForm.wrapperCandidatesText);
  const configDir = discForm.configDir.trim();
  const existingVersionParts = payload.discovery?.versionParts || [];

  if (dirGlob || exeCandidates.length || wrapperCandidates.length || configDir) {
    payload.discovery = {
      dirGlob,
      exeCandidates,
      wrapperCandidates,
      configDir,
      versionParts: existingVersionParts.length
        ? existingVersionParts
        : [{ kind: "exe-cli", optional: true }],
    };
  } else {
    payload.discovery = undefined;
  }

  try {
    const fresh = await bridge.upsertEngine(payload);
    emit("enginesUpdated", fresh);
    panelOpen.value = false;
    emit(
      "toast",
      "success",
      editingId.value
        ? `已更新引擎「${payload.name}」并写回 engines.yaml`
        : `已将引擎「${payload.name}」登记写入 engines.yaml`
    );
  } catch (e) {
    emit("toast", "error", `保存失败: ${String(e)}`);
  }
}

async function removeRegisteredEngine(engine: UnifiedEngineInfo) {
  if (engine.source !== "registry") return;
  if (engine.boundModels.length > 0) {
    emit(
      "toast",
      "warn",
      `引擎「${engine.name}」仍绑定了 ${engine.boundModels.length} 个模型（${engine.boundModels.join(", ")}），请先解绑或迁移`
    );
    return;
  }
  if (typeof window !== "undefined" && !window.confirm(`确认从 engines.yaml 移除后端「${engine.name} (${engine.id})」？（不会删除磁盘二进制文件）`)) return;
  try {
    const fresh = await bridge.removeEngine(engine.id);
    emit("enginesUpdated", fresh);
    delete probes[engine.id];
    emit("toast", "info", `已从 engines.yaml 移除后端「${engine.name}」`);
  } catch (e) {
    emit("toast", "error", `移除失败: ${String(e)}`);
  }
}

/* ---------------------------------------------------------------- *
 * Unified capability verification modal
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

const verifyEngine = computed(() => props.engines.find((e) => e.id === verify.engineId) || null);
const verifyCap = computed(() => verifyEngine.value?.capabilities?.find((c) => c.id === verify.capId) || null);
const audioSrc = computed(() =>
  verifyResult.value?.audioBase64 ? `data:${verifyResult.value.audioMime || "audio/wav"};base64,${verifyResult.value.audioBase64}` : ""
);

function starterPayload(category: string, preferredModel?: string): string {
  const model = preferredModel || props.models[0]?.id || "local-model";
  const map: Record<string, unknown> = {
    text: { model, messages: [{ role: "user", content: "ping" }], max_tokens: 32, temperature: 0, stream: false },
    translate: { model, messages: [{ role: "system", content: "你是专业翻译引擎，仅输出译文。" }, { role: "user", content: "TensorPortal unifies every backend engine." }], temperature: 0 },
    vision: { model, messages: [{ role: "user", content: [{ type: "text", text: "描述这张图片" }, { type: "image_url", image_url: { url: "./probe.png" } }] }] },
    embedding: { model, input: ["TensorPortal capability probe"] },
    asr: { model, language: "zh", response_format: "json" },
    "asr-stream": { model, language: "zh", stream: true },
    tts: { model, input: "TensorPortal 语音合成能力确认", voice: "default", response_format: "wav" },
    image: { prompt: "tactile console ui, 4k", steps: 20, width: 512, height: 512 },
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

function openVerify(engine: UnifiedEngineInfo, capability: EngineCapability) {
  verify.engineId = engine.id;
  verify.capId = capability.id;
  verify.method = mapMethod(capability.probeMethod);
  verify.url = joinUrl(engine.baseUrl, capability.endpointPath);
  verify.payload = starterPayload(capability.category, engine.boundModels[0]);
  verify.filePath = "";
  verify.fileField = capability.category === "asr" || capability.category === "asr-stream" ? "file" : "image";
  verify.scriptPath = engine.wrapperScriptPath || engine.executablePath;
  verify.timeoutSecs = 30;
  verifyResult.value = null;
  verifyError.value = "";
  verifyOpen.value = true;
}

function useModel(modelId: string) {
  if (!modelId) return;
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

async function confirmCapability() {
  const eng = verifyEngine.value;
  if (!eng) return;
  const caps = clone(eng.capabilities || []);
  const target = caps.find((c) => c.id === verify.capId);
  if (!target) return;
  target.confirmed = true;
  target.status = "confirmed";
  const res = verifyResult.value;
  target.evidence = [res ? `实测 ${res.status} · ${res.latencyMs}ms` : "", (target.evidence || "").trim()].filter(Boolean).join(" | ");
  target.lastCheckedAt = stamp();
  try {
    const fresh = await bridge.saveEngineCapabilities(eng.id, caps);
    emit("enginesUpdated", fresh);
    verifyOpen.value = false;
    emit("toast", "success", `能力「${target.name}」已标记为已确认`);
  } catch (e) {
    emit("toast", "error", `保存能力证据失败: ${String(e)}`);
  }
}

/* ---------------------------------------------------------------- *
 * CLI flags introspection modal
 * ---------------------------------------------------------------- */

const cliOpen = ref(false);
const cliBusy = ref(false);
const cliFilter = ref("");
const cliEngine = ref<UnifiedEngineInfo | null>(null);
const cliResult = ref<EngineIntrospectionResult | null>(null);

const cliFlags = computed<CliFlagSpec[]>(() => {
  const flags = cliResult.value?.flags || [];
  const q = cliFilter.value.trim().toLowerCase();
  if (!q) return flags;
  return flags.filter((f) => [f.flag, f.shortFlag, f.valueHint, f.section, f.description].filter(Boolean).join(" ").toLowerCase().includes(q));
});

async function openCli(engine: UnifiedEngineInfo) {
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
    <div class="glass-card hub-head">
      <div class="row-between" style="gap: 10px; flex-wrap: wrap">
        <div>
          <div class="hub-title">统一后端引擎注册表（engines.yaml 单一真相源）</div>
          <div class="muted" style="font-size: 11.5px; margin-top: 3px">
            {{ props.engines.length }} 个后端（engines.yaml 已登记 {{ registryCount }} · runtime/ 自动扫描 {{ autoScannedCount }}）· {{ confirmedTotal }}/{{ capTotal }} 项能力已确认 · 网关 {{ gatewayUrl }}
          </div>
        </div>
        <div class="row" style="gap: 6px; flex-wrap: wrap">
          <button class="tactile-btn btn-sm" :disabled="refreshing" @click="refreshFromDisk">
            <Radar :size="13" /><span>{{ refreshing ? "正在刷新..." : "实时刷新磁盘" }}</span>
          </button>
          <button class="tactile-btn btn-sm" :disabled="probingAll || !!probingId" @click="probeAll">
            <RefreshCw :size="13" /><span>{{ probingAll ? "正在探测..." : "全部探测确认" }}</span>
          </button>
          <button class="tactile-btn btn-sm is-primary" @click="openCreateEngine">
            <Plus :size="13" /><span>新增引擎</span>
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
        <input v-model="query" class="input-box" style="max-width: 220px; margin-left: auto" placeholder="搜索引擎 / ID / 绑定模型" />
      </div>
    </div>

    <div class="grid-2 scroll-y" style="gap: 10px; align-content: start">
      <div v-for="eng in filteredEngines" :key="eng.id" class="glass-card eng-card" :class="{ 'is-disabled': !eng.enabled }">
        <div class="row-between" style="gap: 8px; flex-wrap: wrap">
          <div class="row" style="gap: 7px; flex-wrap: wrap">
            <span
              class="live-dot"
              :class="{
                'is-on': eng.status === 'ready',
                'is-off': eng.status === 'binary_missing',
              }"
              :title="healthLabel(eng)"
            ></span>
            <div style="font-weight: 700; font-size: 13.5px">{{ eng.name }}</div>
            <span class="tag mono">{{ eng.id }}</span>
            <span class="tag is-selfquant" v-if="eng.version">{{ eng.version }}</span>
          </div>
          <div class="row" style="gap: 5px">
            <span class="pill" :class="eng.status === 'ready' ? 'pill-accent' : 'pill-muted'">
              {{
                eng.source === "registry"
                  ? eng.integrationMode === "external-port"
                    ? "engines.yaml · 外部端口"
                    : "engines.yaml"
                  : "runtime/ 自动扫描"
              }} · {{ healthLabel(eng) }}
            </span>
          </div>
        </div>

        <div class="oled-screen" style="margin-top: 8px">
          <div>{{ eng.executablePath || joinUrl(eng.baseUrl, eng.modelsPath) || "未配置路径" }}</div>
          <div v-if="eng.wrapperScriptPath" class="muted">控制入口: {{ eng.wrapperScriptPath }}</div>
          <div style="margin-top: 4px">{{ probes[eng.id]?.text || eng.notes || "实时就绪 · 点击「探测确认」校验端点能力" }}</div>
        </div>

        <!-- Bidirectional bound models from gateway.yaml -->
        <div class="bound-row" style="margin-top: 8px">
          <span class="bound-label">绑定模型 ({{ eng.boundModels.length }}):</span>
          <button
            v-for="mid in eng.boundModels"
            :key="mid"
            class="bound-chip"
            title="点击跳转到对应模型卡"
            @click="emit('openModel', mid)"
          >
            {{ mid }}
          </button>
          <span v-if="!eng.boundModels.length" class="muted" style="font-size: 11px">备用运行时（当前无绑定模型卡）</span>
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
        </div>

        <div class="row engine-actions" style="margin-top: 9px">
          <button
            class="tactile-btn btn-sm"
            :class="{ 'btn-danger': !eng.enabled }"
            :disabled="togglingId === eng.id"
            :title="eng.enabled ? '停用后网关将严格拒绝拉起其绑定模型' : '重新启用该后端引擎'"
            @click="toggleEnabled(eng)"
          >
            <Power :size="12" /><span>{{ eng.enabled ? "已启用" : "已停用" }}</span>
          </button>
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
          <button
            v-if="eng.source === 'registry'"
            class="tactile-btn btn-sm btn-danger"
            :disabled="eng.boundModels.length > 0"
            :title="eng.boundModels.length > 0 ? `仍有 ${eng.boundModels.length} 个模型绑定于此，请先在模型页解绑或迁移` : '从 engines.yaml 移除该引擎'"
            @click="removeRegisteredEngine(eng)"
          >
            <Trash2 :size="12" /><span>移除</span>
          </button>
        </div>
      </div>

      <div v-if="!filteredEngines.length" class="glass-card" style="padding: 22px; text-align: center">
        <div style="font-weight: 700; font-size: 13.5px">当前筛选下没有匹配的后端引擎</div>
        <div class="muted" style="font-size: 11.5px; margin-top: 4px">点击「实时刷新磁盘」同步 engines.yaml 与 runtime/ 目录，或点击「新增引擎」直接热插拔接入任意新后端。</div>
      </div>
    </div>

    <!-- Unified engine add/edit drawer (managed-process & external-port) -->
    <div v-if="panelOpen" class="hub-overlay" @click.self="panelOpen = false">
      <div class="glass-card hub-drawer">
        <div class="row-between">
          <div>
            <div class="hub-title">
              {{
                editingId
                  ? `编辑引擎 · ${draft.name}`
                  : editingSource === "auto-scanned"
                    ? `纳管自动扫描引擎 · ${draft.name}`
                    : "新增后端引擎（写入 engines.yaml）"
              }}
            </div>
            <div class="muted" style="font-size: 11.5px">
              所有本地受管进程与外部端口引擎均热插拔持久化于 engines.yaml，无需重新编译客户端
            </div>
          </div>
          <button class="icon-x" @click="panelOpen = false"><X :size="15" /></button>
        </div>

        <div class="row" style="gap: 6px; flex-wrap: wrap">
          <button
            class="filter-chip"
            :class="{ 'is-active': draft.integrationMode === 'managed-process' }"
            @click="switchDraftMode('managed-process')"
          >
            本机受管进程 (managed-process)
          </button>
          <button
            class="filter-chip"
            :class="{ 'is-active': draft.integrationMode === 'external-port' }"
            @click="switchDraftMode('external-port')"
          >
            外部端口服务 (external-port)
          </button>
        </div>

        <div v-if="draft.integrationMode === 'external-port' && !editingId" class="preset-row">
          <button v-for="p in EXTERNAL_PRESETS" :key="p.id" class="chip-btn" :title="p.hint" @click="applyExternalPreset(p)">
            {{ p.label }}
          </button>
        </div>

        <div class="scroll-y" style="display: flex; flex-direction: column; gap: 10px">
          <div class="grid-2">
            <div>
              <div class="field-label">引擎 ID（gateway.yaml 绑定键）</div>
              <input v-model="draft.id" class="input-box mono" :disabled="Boolean(editingId)" placeholder="basalt-ada / comfyui" />
            </div>
            <div>
              <div class="field-label">引擎名称</div>
              <input v-model="draft.name" class="input-box" placeholder="Basalt-Ada 引擎" />
            </div>
            <div>
              <div class="field-label">引擎家族</div>
              <input v-model="draft.engineFamily" class="input-box" placeholder="Basalt / Seppia / ComfyUI" />
            </div>
            <div>
              <div class="field-label">配置风格</div>
              <select v-model="draft.configStyle" class="select-box">
                <option value="cli-args">cli-args（命令行参数）</option>
                <option value="json-config">json-config（JSON 配置文件）</option>
                <option value="external-api">external-api（外部 HTTP/WS API）</option>
              </select>
            </div>
          </div>

          <template v-if="draft.integrationMode === 'managed-process'">
            <div class="oled-screen" v-if="draft.executablePath || draft.version">
              <div>实时解析版本: {{ draft.version || "—" }}</div>
              <div class="muted">当前命中可执行: {{ draft.executablePath || "未命中（保存后按相对规则实时解析）" }}</div>
              <div v-if="draft.wrapperScriptPath" class="muted">控制脚本: {{ draft.wrapperScriptPath }}</div>
            </div>

            <div class="grid-2">
              <div>
                <div class="field-label">runtime/ 目录匹配规则 (dirGlob，留空则使用固定可执行路径)</div>
                <input v-model="discForm.dirGlob" class="input-box mono" placeholder="basalt-ada 或 llama-b*" />
              </div>
              <div>
                <div class="field-label">相对配置目录 (configDir，可选)</div>
                <input v-model="discForm.configDir" class="input-box mono" placeholder="config" />
              </div>
              <div>
                <div class="field-label">相对可执行候选 (逗号分隔，支持单段 *)</div>
                <input v-model="discForm.exeCandidatesText" class="input-box mono" placeholder="bin/basalt.exe, basalt.exe" />
              </div>
              <div>
                <div class="field-label">相对控制脚本候选 (可选，逗号分隔)</div>
                <input v-model="discForm.wrapperCandidatesText" class="input-box mono" placeholder="serve/server.py" />
              </div>
            </div>

            <div v-if="!discForm.dirGlob.trim()">
              <div class="field-label">固定可执行文件路径（仅在 dirGlob 留空时生效）</div>
              <div class="row">
                <input v-model="draft.executablePath" class="input-box mono" placeholder="指向具体 .exe 或启动脚本" />
                <button class="tactile-btn btn-sm" @click="pickManagedExe"><FolderOpen :size="12" /></button>
              </div>
            </div>

            <div class="grid-2">
              <div>
                <div class="field-label">启动命令模板</div>
                <input v-model="draft.cmdTemplate" class="input-box mono" placeholder='"{exe}" serve {model} --host {host} --port {port}' />
              </div>
              <div>
                <div class="field-label">默认健康检查端点</div>
                <input v-model="draft.defaultCheckEndpoint" class="input-box mono" placeholder="/health" />
              </div>
              <div>
                <div class="field-label">CLI 帮助参数 (helpFlag)</div>
                <input v-model="draft.helpFlag" class="input-box mono" placeholder="--help" />
              </div>
              <div>
                <div class="field-label">CLI 版本参数 (versionFlag)</div>
                <input v-model="draft.versionFlag" class="input-box mono" placeholder="--version" />
              </div>
            </div>
          </template>

          <div v-else class="grid-2">
            <div><div class="field-label">Base URL</div><input v-model="draft.baseUrl" class="input-box mono" placeholder="http://127.0.0.1:8188" /></div>
            <div><div class="field-label">健康路径</div><input v-model="draft.healthPath" class="input-box mono" placeholder="/health" /></div>
            <div><div class="field-label">模型列表路径</div><input v-model="draft.modelsPath" class="input-box mono" placeholder="/v1/models" /></div>
            <div><div class="field-label">默认健康检查端点</div><input v-model="draft.defaultCheckEndpoint" class="input-box mono" placeholder="/v1/models" /></div>
          </div>

          <div>
            <div class="field-label">备注</div>
            <input v-model="draft.notes" class="input-box" placeholder="接入说明 / 特殊参数" />
          </div>

          <div>
            <div class="row-between" style="margin-bottom: 6px; flex-wrap: wrap; gap: 6px">
              <div class="sub-label" style="margin: 0">能力声明与探测方式</div>
              <div class="row" style="gap: 5px; flex-wrap: wrap">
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
                    <input v-model="c.probePayload" class="input-box" placeholder="期望命中字段" />
                    <button class="tactile-btn btn-sm btn-danger" @click="draft.capabilities.splice(i, 1)"><Trash2 :size="12" /></button>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>

        <div class="row" style="justify-content: flex-end">
          <button class="tactile-btn" @click="panelOpen = false">取消</button>
          <button class="tactile-btn is-primary" @click="saveDraft">保存</button>
        </div>
      </div>
    </div>

    <!-- Unified capability verification modal -->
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
            <input v-model="verify.url" class="input-box" :disabled="verify.method === 'SCRIPT'" placeholder="http://127.0.0.1:8848/v1/chat/completions" />
          </div>
          <div v-if="verify.method === 'POST_MULTIPART'">
            <div class="field-label">本地文件</div>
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
            <div class="field-label" style="margin: 0">JSON Payload</div>
            <select class="select-box" style="width: 200px" @change="useModel(($event.target as HTMLSelectElement).value)">
              <option value="">套用模型…</option>
              <option v-for="m in models" :key="m.id" :value="m.id">{{ m.id }}</option>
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

    <!-- CLI flags introspection modal -->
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
.hub-head { padding: 13px 15px; }
.hub-title { font-size: 15px; font-weight: 700; }
.eng-card { padding: 13px 14px; display: flex; flex-direction: column; gap: 2px; transition: opacity 0.18s ease; }
.eng-card.is-disabled { opacity: 0.72; }
.live-dot { width: 8px; height: 8px; border-radius: 50%; background: var(--muted); box-shadow: 0 0 0 2px var(--panel-recess); flex-shrink: 0; }
.live-dot.is-on { background: var(--ok); box-shadow: 0 0 8px var(--ok-soft); }
.live-dot.is-off { background: var(--danger); }
.bound-row { display: flex; flex-wrap: wrap; align-items: center; gap: 5px; }
.bound-label { font-size: 11px; color: var(--muted); font-weight: 600; }
.bound-chip {
  padding: 2px 8px;
  border-radius: 999px;
  font-size: 11px;
  font-family: var(--font-mono);
  border: 1px solid var(--accent-border);
  background: var(--accent-soft);
  color: var(--accent);
  cursor: pointer;
}
.bound-chip:hover { filter: brightness(1.12); }
.cap-row { display: flex; flex-wrap: wrap; gap: 5px; }
.cap-pill {
  display: inline-flex; align-items: center; gap: 4px; padding: 3px 8px; border-radius: 999px;
  font-size: 11px; font-family: var(--font-mono); border: 1px solid var(--panel-border);
  background: var(--panel-recess); color: var(--muted); cursor: pointer;
  transition: all var(--dur-fast) var(--ease-out);
}
.cap-pill:hover { border-color: var(--accent-border); }
.cap-pill.is-ok { color: var(--ok); border-color: rgba(16, 185, 129, 0.38); background: var(--ok-soft); }
.cap-pill.is-wait { color: var(--muted); }
.cap-pill.is-bad { color: var(--danger); border-color: rgba(239, 68, 68, 0.38); background: var(--danger-soft); }
.cap-pill.is-gold { color: var(--warn); border-color: rgba(245, 158, 11, 0.38); background: var(--warn-soft); }
.cap-glyph { font-weight: 700; }
.cap-cat { font-size: 9.5px; opacity: 0.72; }
.engine-actions { flex-wrap: wrap; gap: 6px; }
.field-label { font-size: 11.5px; color: var(--muted); margin-bottom: 5px; }
.sub-label { font-size: 12px; font-weight: 600; color: var(--muted); }
.preset-row { display: flex; flex-wrap: wrap; gap: 5px; }
.cap-editor-list { display: flex; flex-direction: column; gap: 9px; }
.cap-editor-row { padding: 10px; border-radius: calc(var(--panel-radius) - 2px); border: 1px dashed var(--panel-border); background: var(--panel-recess); }
.verify-result { display: flex; flex-direction: column; gap: 6px; }
.flag-table { width: 100%; border-collapse: collapse; font-size: 11.5px; }
.flag-table th { text-align: left; padding: 6px 8px; font-size: 11px; color: var(--muted); border-bottom: 1px solid var(--panel-border); position: sticky; top: 0; background: var(--panel-bg); }
.flag-table td { padding: 6px 8px; border-bottom: 1px solid var(--panel-border); vertical-align: top; line-height: 1.5; }
.hub-overlay { position: fixed; inset: 0; z-index: 70; display: flex; justify-content: flex-end; background: rgba(4, 7, 12, 0.55); backdrop-filter: blur(6px); padding: 12px; }
.hub-overlay.is-center { justify-content: center; align-items: center; }
.hub-drawer { width: min(820px, 100%); max-height: 100%; overflow: hidden; padding: 16px; display: flex; flex-direction: column; gap: 12px; }
.hub-modal { width: min(900px, 100%); max-height: 92vh; overflow-y: auto; padding: 16px; display: flex; flex-direction: column; gap: 11px; }
.icon-x { appearance: none; background: transparent; border: none; color: var(--muted); cursor: pointer; padding: 0 2px; line-height: 1; }
.icon-x:hover { color: var(--accent); }
</style>
