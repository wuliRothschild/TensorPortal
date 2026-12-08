<script setup lang="ts">
import { computed, ref, watch } from "vue";
import {
  AlertTriangle,
  Check,
  ChevronRight,
  Cpu,
  FileCode2,
  FolderOpen,
  ListTree,
  Loader2,
  Plus,
  Save,
  Search,
  Sparkles,
  Terminal,
  Trash2,
  X,
} from "lucide-vue-next";
import { bridge } from "../services/bridge";
import {
  applyCliFlagToCmd,
  buildDescriptionWithEfforts,
  buildModelYamlSnippet,
  deleteModelFromGatewayYaml,
  descriptionPrefixOf,
  detectJsonConfigPathFromCmd,
  flagsToArgsArray,
  parseArgsArrayToFlags,
  parseEffortsFromDescription,
  parseGatewayYaml,
  stripSelfQuantTag,
  tokenizeCommand,
  upsertModelInGatewayYaml,
  updateGlobalGatewayYaml,
  type CliArgEntry,
} from "../services/yamlConfig";
import type { BackendEngine, CliFlagSpec, ModelYamlDraft } from "../types";
import JsonValueNode from "./JsonValueNode.vue";

const props = withDefaults(
  defineProps<{
    open: boolean;
    mode: "create" | "edit" | "clone";
    initialModelId?: string;
    presetEngine?: BackendEngine | null;
    engines: BackendEngine[];
  }>(),
  { initialModelId: "", presetEngine: null }
);

const emit = defineEmits<{
  (e: "close"): void;
  (e: "saved"): void;
  (e: "toast", kind: "info" | "success" | "warn" | "error", text: string): void;
}>();

type TabId = "basic" | "json" | "cmd" | "preview";

const isTauriRuntime =
  typeof window !== "undefined" &&
  Boolean((window as unknown as Record<string, unknown>).__TAURI_INTERNALS__);

const TAB_DEFS: Array<{ id: TabId; label: string; hint: string }> = [
  { id: "basic", label: "基础与网关", hint: "ID / 描述 / 引擎 / 元数据" },
  { id: "json", label: "引擎 JSON 全量参数", hint: "args + 1:1 JSON 树" },
  { id: "cmd", label: "启动命令与 CLI 参数", hint: "cmd / env / --help 拾取" },
  { id: "preview", label: "校验并保存", hint: "YAML 片段与校验" },
];

const activeTab = ref<TabId>("basic");
const loading = ref(false);
const saving = ref(false);
const loadError = ref("");
const validateError = ref("");
const rawYaml = ref("");
const originalId = ref("");
const confirmDelete = ref(false);

const selectedEngineId = ref("");

/* ------------------------------- draft state ---------------------------- */
function emptyDraft(): ModelYamlDraft {
  return {
    id: "",
    name: "",
    description: "",
    capabilities: { context: 0, in: ["text"], out: ["text"], tools: false },
    metadata: {},
    env: [],
    integrationMode: "cmd",
    cmd: "",
    proxy: "",
    cmdStop: "",
    checkEndpoint: "",
    ttl: 0,
    gpuExclusive: false,
  };
}

const draft = ref<ModelYamlDraft>(emptyDraft());

/* --------------------------- description helper ------------------------- */
const descPrefix = ref("");
const descEfforts = ref<string[]>([]);
const descSelfQuant = ref(false);
const customEffort = ref("");
const COMMON_EFFORTS = ["off", "minimal", "low", "medium", "high", "xhigh"];

function syncDescription() {
  draft.value.description = buildDescriptionWithEfforts(
    descPrefix.value,
    descEfforts.value,
    descSelfQuant.value
  );
}

function parseDescriptionIntoHelper() {
  descPrefix.value = descriptionPrefixOf(draft.value.description);
  descEfforts.value = parseEffortsFromDescription(draft.value.description);
  descSelfQuant.value = stripSelfQuantTag(draft.value.description);
}

function toggleEffort(ef: string) {
  const idx = descEfforts.value.indexOf(ef);
  if (idx >= 0) descEfforts.value.splice(idx, 1);
  else descEfforts.value.push(ef);
  syncDescription();
}

function addCustomEffort() {
  const v = customEffort.value.trim();
  if (!v) return;
  if (!descEfforts.value.includes(v)) descEfforts.value.push(v);
  customEffort.value = "";
  syncDescription();
}

/* ------------------------------ engine state ---------------------------- */
const selectedEngine = computed<BackendEngine | null>(
  () => props.engines.find((e) => e.id === selectedEngineId.value) || null
);

const externalEngines = computed(() => props.engines.filter((e) => e.integrationMode === "external-port"));

function engineLabel(e: BackendEngine): string {
  const ver = e.version ? ` ${e.version}` : "";
  return `${e.name}${ver}${e.enabled ? "" : " · 已停用"}`;
}

function applyEngineDefaults() {
  const e = selectedEngine.value;
  if (!e) return;
  emit("toast", "info", `已载入 ${e.name} 默认参数`);
  const engineTag = [e.name, e.version].filter(Boolean).join(" ");
  draft.value.metadata.engine = engineTag;
  if (e.defaultCheckEndpoint) draft.value.checkEndpoint = e.defaultCheckEndpoint;
  if (e.integrationMode === "external-port" && e.baseUrl) {
    draft.value.integrationMode = "proxy";
    draft.value.proxy = e.baseUrl;
  }
  if (e.configStyle === "json-config") {
    const tmpl = (e.cmdTemplate || "").trim();
    if (tmpl && !draft.value.cmd.trim()) {
      draft.value.cmd = tmpl;
    }
    const detected = detectJsonConfigPathFromCmd(draft.value.cmd) || guessJsonPathFromEngine(e);
    if (detected && !jsonPath.value) {
      jsonPath.value = detected;
      void loadJsonConfig(detected);
    }
  }
}

function guessJsonPathFromEngine(e: BackendEngine): string {
  const dir = (e.configDir || "").trim();
  const id = (draft.value.id || "").trim();
  if (!dir || !id) return "";
  const sep = dir.includes("\\") ? "\\" : "/";
  return `${dir.replace(/[\\/]+$/, "")}${sep}${id}.json`;
}

/* --------------------------- JSON config state -------------------------- */
const jsonPath = ref("");
const jsonValue = ref<Record<string, unknown> | null>(null);
const jsonRawText = ref("");
const jsonDirty = ref(false);
const jsonLoading = ref(false);
const jsonError = ref("");
const jsonAvailable = ref<string[]>([]);
const jsonPathCustom = ref(false);

async function refreshJsonList() {
  const e = selectedEngine.value;
  if (!e || !isTauriRuntime) {
    jsonAvailable.value = [];
    return;
  }
  try {
    jsonAvailable.value = await bridge.listEngineJsonConfigs(e.configDir || "");
  } catch {
    jsonAvailable.value = [];
  }
}

async function loadJsonConfig(path: string) {
  const target = (path || "").trim();
  if (!target) return;
  if (!isTauriRuntime) {
    jsonValue.value = {
      exe: "./runtime/llama.cpp/llama-server",
      cwd: "./runtime",
      tokenizer: "auto",
      model_name: draft.value.name || draft.value.id || "local-model",
      fit_max_tokens: 8192,
      vision: { enabled: false, mmproj: "" },
      env: { CUDA_VISIBLE_DEVICES: "0" },
      lib_dirs: [],
      idle_unload_s: 900,
      parallel: 1,
      gpu: { layers: 99, split_mode: "layer" },
      args: [
        "--ctx-size",
        "262144",
        "--flash-attn",
        "--cache-type-k",
        "q8_0",
        "--n-gpu-layers",
        "99",
      ],
    };
    jsonRawText.value = JSON.stringify(jsonValue.value, null, 1);
    jsonDirty.value = false;
    jsonError.value = "";
    refreshArgRows();
    return;
  }
  jsonLoading.value = true;
  jsonError.value = "";
  try {
    const payload = await bridge.readJsonConfigFile(target);
    jsonPath.value = payload.path || target;
    jsonValue.value = payload.value || {};
    jsonRawText.value = payload.rawText || "";
    jsonDirty.value = false;
    refreshArgRows();
  } catch (err) {
    jsonError.value = String(err);
    jsonValue.value = {};
    jsonRawText.value = "";
  } finally {
    jsonLoading.value = false;
  }
}

async function pickJsonFile() {
  if (!isTauriRuntime) return;
  try {
    const picked = await bridge.pickAnyFile("选择引擎 JSON 配置文件", ["json"]);
    if (picked) {
      jsonPath.value = picked;
      jsonPathCustom.value = true;
      await loadJsonConfig(picked);
    }
  } catch (err) {
    emit("toast", "error", String(err));
  }
}

/** 用于下拉选择已有配置 */
function onJsonPathSelect(ev: Event) {
  const value = (ev.target as HTMLSelectElement).value;
  if (value === "__custom__") {
    jsonPathCustom.value = true;
    return;
  }
  jsonPathCustom.value = true;
  jsonPath.value = value;
  void loadJsonConfig(value);
}

function startNewJsonConfig() {
  jsonPathCustom.value = true;
  if (!jsonPath.value) jsonPath.value = guessJsonPathFromEngine(selectedEngine.value || ({} as BackendEngine));
  jsonValue.value = jsonValue.value || {};
  jsonDirty.value = true;
  refreshArgRows();
  emit("toast", "info", "已新建 JSON 配置草稿，保存时会写入磁盘");
}

function onJsonTreeUpdate(next: unknown) {
  jsonValue.value = (next ?? {}) as Record<string, unknown>;
  jsonDirty.value = true;
  probeCmdForJsonPath();
}

function probeCmdForJsonPath() {
  const p = detectJsonConfigPathFromCmd(draft.value.cmd);
  if (p && !jsonPath.value) jsonPath.value = p;
}

/* ------------------------------ args editor ----------------------------- */
const argRows = ref<CliArgEntry[]>([]);
let suppressArgSync = false;

function refreshArgRows() {
  const args = jsonValue.value?.args;
  suppressArgSync = true;
  argRows.value = Array.isArray(args) ? parseArgsArrayToFlags(args.map(String)) : [];
  suppressArgSync = false;
}

function commitArgRows() {
  if (!jsonValue.value) jsonValue.value = {};
  jsonValue.value.args = flagsToArgsArray(argRows.value);
  jsonDirty.value = true;
}

function addArgRow(flag = "", value = "", hasValue = true) {
  argRows.value.push({ flag, value, hasValue });
  commitArgRows();
}

function removeArgRow(index: number) {
  argRows.value.splice(index, 1);
  commitArgRows();
}

function updateArgRow(index: number, patch: Partial<CliArgEntry>) {
  const row = argRows.value[index];
  if (!row) return;
  Object.assign(row, patch);
  commitArgRows();
}

const newFlagName = ref("--");
const newFlagValue = ref("");

function addCustomFlagRow() {
  const flag = newFlagName.value.trim();
  if (!flag || flag === "--" || flag === "-") return;
  addArgRow(flag, newFlagValue.value, newFlagValue.value !== "");
  newFlagName.value = "--";
  newFlagValue.value = "";
}

watch(
  () => JSON.stringify(jsonValue.value?.args ?? null),
  () => {
    if (suppressArgSync) return;
    refreshArgRows();
  }
);

/* --------------------------- CLI introspection -------------------------- */
const cliFlags = ref<CliFlagSpec[]>([]);
const cliVersionText = ref("");
const cliError = ref("");
const cliLoading = ref(false);
const flagPickerMode = ref<"none" | "json" | "cmd">("none");
const flagQuery = ref("");
const flagSectionFilter = ref("");

async function introspectEngine() {
  const e = selectedEngine.value;
  cliFlags.value = [];
  cliVersionText.value = "";
  cliError.value = "";
  if (!e) return;
  if (!isTauriRuntime) {
    cliFlags.value = [
      { flag: "--ctx-size", shortFlag: "-c", valueHint: "N", choices: [], isBoolean: false, defaultValue: "262144", section: "采样与上下文", description: "上下文长度" },
      { flag: "--flash-attn", shortFlag: null, valueHint: null, choices: ["on", "off", "auto"], isBoolean: false, defaultValue: "auto", section: "性能", description: "Flash Attention 策略" },
      { flag: "--n-gpu-layers", shortFlag: "-ngl", valueHint: "N", choices: [], isBoolean: false, defaultValue: "99", section: "GPU 卸载", description: "卸载到 GPU 的层数" },
      { flag: "--cache-type-k", shortFlag: null, valueHint: "TYPE", choices: ["f16", "q8_0", "q4_0"], isBoolean: false, defaultValue: "f16", section: "KV Cache", description: "K 缓存量化类型" },
      { flag: "--threads", shortFlag: "-t", valueHint: "N", choices: [], isBoolean: false, defaultValue: "8", section: "性能", description: "线程数" },
      { flag: "--verbose", shortFlag: "-v", valueHint: null, choices: [], isBoolean: true, defaultValue: null, section: "日志", description: "详细日志" },
    ];
    cliVersionText.value = `${e.name} ${e.version}（预览模式示例帮助）`;
    return;
  }
  cliLoading.value = true;
  try {
    const res = await bridge.introspectEngineCli(
      e.executablePath,
      e.wrapperScriptPath,
      e.helpFlag,
      e.versionFlag
    );
    cliFlags.value = res.flags || [];
    cliVersionText.value = res.versionText || "";
    cliError.value = res.ok ? "" : res.error || "无法从该引擎读取 --help 输出";
    if (!res.flags?.length && res.error) {
      emit("toast", "warn", `CLI 自省未取得参数: ${res.error}`);
    }
  } catch (err) {
    cliError.value = String(err);
  } finally {
    cliLoading.value = false;
  }
}

const filteredCliFlags = computed(() => {
  const q = flagQuery.value.trim().toLowerCase();
  return cliFlags.value.filter((f) => {
    if (flagSectionFilter.value && f.section !== flagSectionFilter.value) return false;
    if (!q) return true;
    return `${f.flag} ${f.shortFlag || ""} ${f.description} ${f.section} ${f.valueHint || ""}`
      .toLowerCase()
      .includes(q);
  });
});

const cliSections = computed(() => {
  const set = new Set<string>();
  for (const f of cliFlags.value) if (f.section) set.add(f.section);
  return Array.from(set);
});

function openFlagPicker(mode: "json" | "cmd") {
  flagPickerMode.value = flagPickerMode.value === mode ? "none" : mode;
  flagQuery.value = "";
  if (!cliFlags.value.length) void introspectEngine();
}

function insertFlagFromHelp(spec: CliFlagSpec) {
  const suggested = spec.defaultValue ?? spec.choices[0] ?? "";
  if (flagPickerMode.value === "json") {
    addArgRow(spec.flag, spec.isBoolean ? "" : suggested, !spec.isBoolean);
    emit("toast", "success", `已插入 ${spec.flag} 到 args`);
  } else if (flagPickerMode.value === "cmd") {
    draft.value.cmd = applyCliFlagToCmd(draft.value.cmd, spec.flag, spec.isBoolean ? undefined : suggested);
    emit("toast", "success", `已写入 ${spec.flag} 到启动命令`);
  }
}

/* ---------------------------- cmd / env state --------------------------- */
const cmdPreviewTokens = computed(() => tokenizeCommand(draft.value.cmd).flat().slice(0, 40));

function addEnvRow() {
  draft.value.env.push({ key: "", value: "" });
}

function removeEnvRow(index: number) {
  draft.value.env.splice(index, 1);
}

function applyEngineEnvDefaults() {
  const e = selectedEngine.value;
  if (!e) return;
  let added = 0;
  for (const [k, v] of Object.entries(e.envDefaults || {})) {
    if (!draft.value.env.some((row) => row.key === k)) {
      draft.value.env.push({ key: k, value: v });
      added++;
    }
  }
  emit("toast", added ? "success" : "info", added ? `已补入 ${added} 条引擎默认环境变量` : "引擎默认环境变量已全部存在");
}

function pickProxyEngine(e: BackendEngine) {
  draft.value.integrationMode = "proxy";
  draft.value.proxy = e.baseUrl || "";
  if (!draft.value.metadata.engine) draft.value.metadata.engine = [e.name, e.version].filter(Boolean).join(" ");
}

/* ------------------------------- lifecycle ------------------------------ */
const MOCK_YAML = `# TensorPortal · native gateway.yaml (browser preview mock)
# ============================================================================
macros:
  llama_server: "./runtime/llama.cpp/llama-server"

# ============================== models ======================================
models:
  "Qwen2.5-14B-Instruct":
    name: "Qwen/Qwen2.5-14B-Instruct-GGUF"
    description: "llama.cpp-32K-chat"
    capabilities:
      context: 32768
      in: ["text"]
      out: ["text"]
      tools: true
    metadata:
      context_window: 32768
      max_output_tokens: 8192
      engine: "llama.cpp"
      quantization: "Q4_K_M"
      kv_cache: "q8_0"
      vision_residency: "none"
      concurrency: 4
      custom_quantized: false
    env:
      - "CUDA_VISIBLE_DEVICES=0"
    cmd: |
      "\${llama_server}"
      -m "./models/qwen2.5-14b-instruct-q4_k_m.gguf"
      --port \${PORT}
      --ctx-size 32768
    checkEndpoint: "/health"
    ttl: 900

groups:
  gpu-exclusive:
    swap: true
    exclusive: true
    members:
      - "Qwen2.5-14B-Instruct"
`;

function guessEngine(): void {
  const metaEngine = String(draft.value.metadata?.engine ?? "").toLowerCase();
  const cmd = (draft.value.cmd || "").toLowerCase();
  const match = props.engines.find((e) => {
    const name = (e.name || "").toLowerCase();
    const family = (e.engineFamily || "").toLowerCase();
    const exe = (e.executablePath || "").toLowerCase();
    if (metaEngine && (metaEngine.includes(name) || (family && metaEngine.includes(family)))) return true;
    if (exe && cmd.includes(exe)) return true;
    return false;
  });
  selectedEngineId.value = match?.id || props.presetEngine?.id || props.engines[0]?.id || "";
}

async function init() {
  loading.value = true;
  loadError.value = "";
  validateError.value = "";
  confirmDelete.value = false;
  activeTab.value = "basic";
  cliFlags.value = [];
  cliVersionText.value = "";
  cliError.value = "";
  jsonPath.value = "";
  jsonValue.value = null;
  jsonRawText.value = "";
  jsonDirty.value = false;
  jsonError.value = "";
  flagPickerMode.value = "none";
  originalId.value = "";

  let yamlText = MOCK_YAML;
  if (isTauriRuntime) {
    try {
      const payload = await bridge.readGatewayYaml();
      if (payload?.content) yamlText = payload.content;
      else if (!payload?.exists) yamlText = "models: {}\n";
    } catch (err) {
      loadError.value = `读取 gateway.yaml 失败: ${String(err)}`;
      yamlText = "models: {}\n";
    }
  }
  rawYaml.value = yamlText;

  const parsed = parseGatewayYaml(yamlText);
  const targetId = props.initialModelId || "";
  const existing = targetId ? parsed.models[targetId] : undefined;

  if (existing && (props.mode === "edit" || props.mode === "clone")) {
    draft.value = JSON.parse(JSON.stringify(existing)) as ModelYamlDraft;
    if (props.mode === "edit") {
      originalId.value = targetId;
    } else {
      draft.value.id = `${targetId}-copy`;
      originalId.value = targetId;
    }
  } else {
    const base = emptyDraft();
    if (props.presetEngine) {
      base.metadata.engine = [props.presetEngine.name, props.presetEngine.version].filter(Boolean).join(" ");
      base.checkEndpoint = props.presetEngine.defaultCheckEndpoint || "";
      base.cmd = props.presetEngine.cmdTemplate || "";
      if (props.presetEngine.integrationMode === "external-port") {
        base.integrationMode = "proxy";
        base.proxy = props.presetEngine.baseUrl || "";
      }
    }
    draft.value = base;
  }

  parseDescriptionIntoHelper();
  guessEngine();
  await refreshJsonList();

  const detectedPath = detectJsonConfigPathFromCmd(draft.value.cmd);
  if (detectedPath) {
    jsonPath.value = detectedPath;
    jsonPathCustom.value = true;
    await loadJsonConfig(detectedPath);
  } else if (jsonValue.value === null) {
    jsonPath.value = "";
    refreshArgRows();
  }

  void introspectEngine();
  loading.value = false;
}

watch(
  () => props.open,
  (open) => {
    if (open) void init();
  },
  { immediate: true }
);

watch(
  () => props.presetEngine?.id,
  () => {
    if (props.open) guessEngine();
  }
);

/* --------------------------------- save --------------------------------- */
const yamlSnippet = computed(() => {
  try {
    return buildModelYamlSnippet(draft.value, originalId.value || undefined);
  } catch (err) {
    return `# 预览生成失败: ${String(err)}`;
  }
});

const globalPreview = computed(() => {
  try {
    return updateGlobalGatewayYaml(rawYaml.value, {}).slice(0, 0);
  } catch {
    return "";
  }
});

const jsonPreview = computed(() => {
  if (!jsonValue.value) return "";
  try {
    return JSON.stringify(jsonValue.value, null, 1);
  } catch {
    return "";
  }
});

const canSave = computed(() => Boolean(draft.value.id.trim()) && !saving.value);

function validateDraft(): string {
  const id = draft.value.id.trim();
  if (!id) return "模型 ID 不能为空";
  if (/\s/.test(id)) return "模型 ID 不能包含空格";
  if (draft.value.integrationMode === "cmd" && !draft.value.cmd.trim()) {
    return "受管本地进程模式必须填写启动命令 cmd（可切换到外部端口代理模式）";
  }
  if (draft.value.integrationMode === "proxy" && !draft.value.proxy.trim()) {
    return "外部端口代理模式必须填写 proxy 地址";
  }
  return "";
}

async function handleSave() {
  validateError.value = "";
  const problem = validateDraft();
  if (problem) {
    validateError.value = problem;
    emit("toast", "warn", problem);
    return;
  }
  saving.value = true;
  try {
    // 1) 先写引擎 JSON（若有改动）
    if (jsonDirty.value && jsonPath.value.trim() && jsonValue.value) {
      if (isTauriRuntime) {
        await bridge.writeJsonConfigFile(jsonPath.value.trim(), jsonValue.value, 1);
      }
    }
    // 2) 再计算 YAML 并原子校验写入
    const nextYaml = upsertModelInGatewayYaml(
      rawYaml.value,
      { ...draft.value, id: draft.value.id.trim() },
      originalId.value || undefined
    );
    if (isTauriRuntime) {
      await bridge.validateAndWriteGatewayYaml(nextYaml);
    } else {
      rawYaml.value = nextYaml;
    }
    emit("toast", "success", `${props.mode === "edit" ? "已更新" : "已创建"}模型 ${draft.value.id.trim()}`);
    emit("saved");
    emit("close");
  } catch (err) {
    validateError.value = String(err);
    emit("toast", "error", `校验未通过: ${String(err)}`);
    activeTab.value = "preview";
  } finally {
    saving.value = false;
  }
}

async function handleDelete() {
  const id = originalId.value || draft.value.id.trim();
  if (!id) return;
  saving.value = true;
  try {
    const nextYaml = deleteModelFromGatewayYaml(rawYaml.value, id);
    if (isTauriRuntime) await bridge.validateAndWriteGatewayYaml(nextYaml);
    else rawYaml.value = nextYaml;
    emit("toast", "success", `已删除模型 ${id}`);
    emit("saved");
    emit("close");
  } catch (err) {
    validateError.value = String(err);
    emit("toast", "error", `删除失败: ${String(err)}`);
  } finally {
    saving.value = false;
  }
}

function requestClose() {
  if (saving.value) return;
  emit("close");
}

/* ------------------------------ small helpers --------------------------- */
const capInText = computed({
  get: () => (draft.value.capabilities.in || []).join(", "),
  set: (v: string) => {
    draft.value.capabilities.in = v
      .split(/[,，]/)
      .map((s) => s.trim())
      .filter(Boolean);
  },
});
const capOutText = computed({
  get: () => (draft.value.capabilities.out || []).join(", "),
  set: (v: string) => {
    draft.value.capabilities.out = v
      .split(/[,，]/)
      .map((s) => s.trim())
      .filter(Boolean);
  },
});

const metadataFieldDefs: Array<{ key: string; label: string; kind: "text" | "number" | "bool"; placeholder: string }> = [
  { key: "context_window", label: "上下文窗口", kind: "number", placeholder: "1048576" },
  { key: "max_output_tokens", label: "最大输出 tokens", kind: "number", placeholder: "131072" },
  { key: "engine", label: "引擎标识", kind: "text", placeholder: "例如 Strata / NInfer / llama.cpp" },
  { key: "quantization", label: "量化结构", kind: "text", placeholder: "UD-Q4_K_XL" },
  { key: "drafter", label: "投机草稿器", kind: "text", placeholder: "DFlash2 K=7" },
  { key: "kv_cache", label: "KV Cache", kind: "text", placeholder: "int8 (32K resident)" },
  { key: "vision_residency", label: "视觉驻留", kind: "text", placeholder: "gpu-elastic / cpu" },
  { key: "concurrency", label: "并发路数", kind: "number", placeholder: "1" },
  { key: "custom_quantized", label: "自量化 Self-Quant", kind: "bool", placeholder: "" },
  { key: "calibration", label: "校准配方", kind: "text", placeholder: "NInfer-v3 A16Only" },
];

function metaText(key: string): string {
  const v = draft.value.metadata?.[key];
  return v === undefined || v === null ? "" : String(v);
}

function setMetaText(key: string, value: string) {
  if (!draft.value.metadata) draft.value.metadata = {};
  if (value === "") delete draft.value.metadata[key];
  else draft.value.metadata[key] = value;
}

function metaNumber(key: string): number | undefined {
  const v = draft.value.metadata?.[key];
  const n = typeof v === "number" ? v : Number(v);
  return Number.isFinite(n) ? n : undefined;
}

function setMetaNumber(key: string, value: string) {
  if (!draft.value.metadata) draft.value.metadata = {};
  if (value === "") delete draft.value.metadata[key];
  else {
    const n = Number(value);
    draft.value.metadata[key] = Number.isFinite(n) ? n : value;
  }
}

function metaBool(key: string): boolean {
  return Boolean(draft.value.metadata?.[key]);
}

function setMetaBool(key: string, value: boolean) {
  if (!draft.value.metadata) draft.value.metadata = {};
  draft.value.metadata[key] = value;
}

const modeLabel = computed(() => {
  switch (props.mode) {
    case "create":
      return "创建新模型";
    case "clone":
      return "克隆模型";
    default:
      return "配置模型";
  }
});
</script>

<template>
  <Teleport to="body">
    <Transition name="tp-modal">
      <div v-if="open" class="tp-modal-overlay" @click.self="requestClose">
        <div class="tp-modal glass-card" role="dialog" aria-modal="true">
          <!-- Header -->
          <header class="tp-modal-head">
            <div class="row" style="gap: 10px; min-width: 0">
              <span class="modal-mark"><Cpu :size="16" /></span>
              <div style="min-width: 0">
                <div class="modal-eyebrow">MODEL CONFIGURATOR · 1:1 GATEWAY SCHEMA</div>
                <div class="modal-title">
                  {{ modeLabel }}
                  <span class="mono modal-id">{{ draft.id || "未命名模型" }}</span>
                </div>
              </div>
            </div>
            <div class="row" style="gap: 8px">
              <span v-if="jsonDirty" class="tag" style="color: var(--warn); border-color: rgba(245, 158, 11, 0.4)">
                JSON 未写入
              </span>
              <button class="icon-close" type="button" title="关闭" @click="requestClose">
                <X :size="14" />
              </button>
            </div>
          </header>

          <!-- Tabs -->
          <nav class="modal-tabs">
            <button
              v-for="tab in TAB_DEFS"
              :key="tab.id"
              :class="['filter-chip', 'modal-tab', { 'is-active': activeTab === tab.id }]"
              type="button"
              @click="activeTab = tab.id"
            >
              <span>{{ tab.label }}</span>
              <span class="modal-tab-hint">{{ tab.hint }}</span>
            </button>
          </nav>

          <!-- Body -->
          <div class="modal-body">
            <div v-if="loading" class="modal-loading mono">
              <Loader2 :size="15" class="spin" />
              <span>正在读取 gateway.yaml 与引擎参数...</span>
            </div>

            <div v-else-if="loadError" class="modal-error">
              <AlertTriangle :size="14" />
              <span>{{ loadError }}</span>
            </div>

            <div v-else-if="validateError" class="modal-error">
              <AlertTriangle :size="14" />
              <span class="selectable">{{ validateError }}</span>
            </div>

            <template v-else>
              <!-- ============================= TAB: BASIC ==================== -->
              <section v-if="activeTab === 'basic'" class="tab-pane">
                <div class="grid-2">
                  <div class="field">
                    <div class="field-label">模型 ID（网关路由键）</div>
                    <input v-model="draft.id" class="input-box mono" placeholder="例如 Qwen2.5-14B-Instruct" />
                  </div>
                  <div class="field">
                    <div class="field-label">模型仓库 / 名称</div>
                    <input v-model="draft.name" class="input-box mono" placeholder="Qwen/Qwen2.5-14B-Instruct-GGUF" />
                  </div>
                </div>

                <!-- description + efforts helper -->
                <div class="glass-sub pad">
                  <div class="field-label row-between" style="margin-bottom: 8px">
                    <span>网关描述（含思考等级与自量化标记）</span>
                    <button class="btn btn-sm btn-ghost" type="button" @click="parseDescriptionIntoHelper">
                      <Sparkles :size="12" />
                      <span>从描述解析</span>
                    </button>
                  </div>
                  <input v-model="draft.description" class="input-box mono" placeholder="Strata-1M-off/low/medium/xhigh" />

                  <div class="grid-2" style="margin-top: 10px">
                    <div class="field">
                      <div class="field-label">描述前缀（引擎-上下文）</div>
                      <input
                        v-model="descPrefix"
                        class="input-box mono"
                        placeholder="Strata-1M"
                        @input="syncDescription"
                      />
                    </div>
                    <div class="field">
                      <div class="field-label">自量化标记</div>
                      <label class="tp-switch row" style="gap: 8px">
                        <input v-model="descSelfQuant" type="checkbox" @change="syncDescription" />
                        <span class="tp-rocker"></span>
                        <span class="mono muted" style="font-size: 11px">
                          {{ descSelfQuant ? "[Self-Quant] 已启用" : "未标记自量化" }}
                        </span>
                      </label>
                    </div>
                  </div>

                  <div class="field" style="margin-top: 10px">
                    <div class="field-label">思考等级档位 (Reasoning Effort)</div>
                    <div class="row" style="flex-wrap: wrap; gap: 6px">
                      <button
                        v-for="ef in COMMON_EFFORTS"
                        :key="ef"
                        :class="['filter-chip', { 'is-active': descEfforts.includes(ef) }]"
                        type="button"
                        @click="toggleEffort(ef)"
                      >
                        {{ ef }}
                      </button>
                      <button
                        v-for="ef in descEfforts.filter((e) => !COMMON_EFFORTS.includes(e))"
                        :key="ef"
                        class="filter-chip is-active"
                        type="button"
                        @click="toggleEffort(ef)"
                      >
                        {{ ef }}
                      </button>
                      <input
                        v-model="customEffort"
                        class="input-box mono"
                        style="width: 108px; padding: 4px 8px; font-size: 11px"
                        placeholder="自定义档位"
                        @keyup.enter="addCustomEffort"
                      />
                      <button class="btn btn-sm btn-ghost" type="button" @click="addCustomEffort">
                        <Plus :size="12" />
                      </button>
                    </div>
                  </div>
                </div>

                <!-- Engine picker -->
                <div class="glass-sub pad">
                  <div class="field-label">绑定引擎（来自扩展中心注册表）</div>
                  <div class="row" style="gap: 8px; margin-top: 6px">
                    <select v-model="selectedEngineId" class="select-box mono" style="flex: 1">
                      <option value="">未绑定引擎</option>
                      <option v-for="e in engines" :key="e.id" :value="e.id">{{ engineLabel(e) }}</option>
                    </select>
                    <button class="btn btn-sm btn-primary" type="button" :disabled="!selectedEngine" @click="applyEngineDefaults">
                      <Sparkles :size="12" />
                      <span>应用引擎默认值</span>
                    </button>
                  </div>
                  <div v-if="selectedEngine" class="mono muted" style="font-size: 10.5px; margin-top: 6px; line-height: 1.7">
                    <div>集成方式：{{ selectedEngine.integrationMode }} · 配置风格：{{ selectedEngine.configStyle }}</div>
                    <div>可执行文件：{{ selectedEngine.executablePath || "-" }}</div>
                    <div>配置目录：{{ selectedEngine.configDir || "-" }}</div>
                  </div>
                </div>

                <!-- Integration mode -->
                <div class="glass-sub pad">
                  <div class="field-label" style="margin-bottom: 8px">集成模式</div>
                  <div class="row" style="flex-wrap: wrap; gap: 8px">
                    <button
                      :class="['filter-chip', { 'is-active': draft.integrationMode === 'cmd' }]"
                      type="button"
                      @click="draft.integrationMode = 'cmd'"
                    >
                      受管本地进程 (cmd)
                    </button>
                    <button
                      :class="['filter-chip', { 'is-active': draft.integrationMode === 'proxy' }]"
                      type="button"
                      @click="draft.integrationMode = 'proxy'"
                    >
                      外部端口代理 (proxy)
                    </button>
                  </div>

                  <div v-if="draft.integrationMode === 'proxy'" style="margin-top: 10px">
                    <div class="field-label">上游地址 proxy</div>
                    <input v-model="draft.proxy" class="input-box mono" placeholder="http://127.0.0.1:18204" />
                    <div v-if="externalEngines.length" class="row" style="flex-wrap: wrap; gap: 6px; margin-top: 8px">
                      <span class="muted" style="font-size: 11px">从已发现的外部引擎选择：</span>
                      <button
                        v-for="e in externalEngines"
                        :key="e.id"
                        class="filter-chip"
                        type="button"
                        @click="pickProxyEngine(e)"
                      >
                        {{ e.name }} · {{ e.baseUrl }}
                      </button>
                    </div>
                    <div class="muted" style="font-size: 11px; margin-top: 6px">
                      代理模式不会启动本地进程，YAML 中会移除 cmd / cmdStop 并写入 proxy。
                    </div>
                  </div>
                  <div v-else class="muted" style="font-size: 11px; margin-top: 8px">
                    受管模式需要完整启动命令，请在「启动命令与 CLI 参数」页填写 cmd。
                  </div>
                </div>

                <!-- Metadata -->
                <div class="glass-sub pad">
                  <div class="field-label" style="margin-bottom: 8px">元数据 metadata（网关展示用）</div>
                  <div class="meta-grid">
                    <div v-for="f in metadataFieldDefs" :key="f.key" class="field">
                      <div class="field-label">{{ f.label }}</div>
                      <label v-if="f.kind === 'bool'" class="tp-switch row" style="gap: 8px">
                        <input
                          type="checkbox"
                          :checked="metaBool(f.key)"
                          @change="setMetaBool(f.key, ($event.target as HTMLInputElement).checked)"
                        />
                        <span class="tp-rocker"></span>
                      </label>
                      <input
                        v-else-if="f.kind === 'number'"
                        class="input-box mono"
                        type="number"
                        :value="metaNumber(f.key) ?? ''"
                        :placeholder="f.placeholder"
                        @input="setMetaNumber(f.key, ($event.target as HTMLInputElement).value)"
                      />
                      <input
                        v-else
                        class="input-box mono"
                        :value="metaText(f.key)"
                        :placeholder="f.placeholder"
                        @input="setMetaText(f.key, ($event.target as HTMLInputElement).value)"
                      />
                    </div>
                  </div>
                </div>

                <!-- Capabilities -->
                <div class="glass-sub pad">
                  <div class="field-label" style="margin-bottom: 8px">能力声明 capabilities</div>
                  <div class="grid-2">
                    <div class="field">
                      <div class="field-label">上下文 context</div>
                      <input v-model.number="draft.capabilities.context" class="input-box mono" type="number" placeholder="1048576" />
                    </div>
                    <div class="field">
                      <div class="field-label">工具调用 tools</div>
                      <label class="tp-switch row" style="gap: 8px">
                        <input v-model="draft.capabilities.tools" type="checkbox" />
                        <span class="tp-rocker"></span>
                      </label>
                    </div>
                    <div class="field">
                      <div class="field-label">输入模态 in（逗号分隔）</div>
                      <input v-model="capInText" class="input-box mono" placeholder="text, image" />
                    </div>
                    <div class="field">
                      <div class="field-label">输出模态 out（逗号分隔）</div>
                      <input v-model="capOutText" class="input-box mono" placeholder="text" />
                    </div>
                  </div>
                </div>

                <!-- TTL / checkEndpoint / gpu exclusive -->
                <div class="glass-sub pad">
                  <div class="grid-3">
                    <div class="field">
                      <div class="field-label">空闲卸载 ttl（秒，0 表示不设置）</div>
                      <input v-model.number="draft.ttl" class="input-box mono" type="number" placeholder="1800" />
                    </div>
                    <div class="field">
                      <div class="field-label">健康检查 checkEndpoint</div>
                      <input v-model="draft.checkEndpoint" class="input-box mono" placeholder="/health" />
                    </div>
                    <div class="field">
                      <div class="field-label">独占 GPU 组</div>
                      <label class="tp-switch row" style="gap: 8px">
                        <input v-model="draft.gpuExclusive" type="checkbox" />
                        <span class="tp-rocker"></span>
                        <span class="mono muted" style="font-size: 11px">
                          {{ draft.gpuExclusive ? "gpu-exclusive 成员" : "共享调度" }}
                        </span>
                      </label>
                    </div>
                  </div>
                </div>
              </section>

              <!-- ============================== TAB: JSON ==================== -->
              <section v-else-if="activeTab === 'json'" class="tab-pane">
                <div class="glass-sub pad">
                  <div class="field-label" style="margin-bottom: 8px">引擎 JSON 配置路径</div>
                  <div class="row" style="gap: 8px; flex-wrap: wrap">
                    <select class="select-box mono" style="flex: 1; min-width: 220px" :value="jsonPath" @change="onJsonPathSelect">
                      <option value="">未绑定 JSON 配置</option>
                      <option v-for="p in jsonAvailable" :key="p" :value="p">{{ p }}</option>
                      <option value="__custom__">手动输入自定义路径…</option>
                    </select>
                    <button class="btn btn-sm" type="button" @click="pickJsonFile">
                      <FolderOpen :size="12" />
                      <span>浏览</span>
                    </button>
                    <button class="btn btn-sm" type="button" @click="startNewJsonConfig">
                      <Plus :size="12" />
                      <span>新建配置路径</span>
                    </button>
                    <button class="btn btn-sm" type="button" :disabled="jsonLoading" @click="loadJsonConfig(jsonPath)">
                      <FileCode2 :size="12" />
                      <span>{{ jsonLoading ? "读取中..." : "重新载入" }}</span>
                    </button>
                  </div>
                  <input
                    v-model="jsonPath"
                    class="input-box mono"
                    style="margin-top: 8px"
                    placeholder="./configs/model.json"
                    @change="loadJsonConfig(jsonPath)"
                  />
                  <div v-if="jsonError" class="modal-error" style="margin-top: 8px">
                    <AlertTriangle :size="13" />
                    <span class="selectable">{{ jsonError }}</span>
                  </div>
                </div>

                <!-- args structured editor -->
                <div class="glass-sub pad">
                  <div class="row-between" style="margin-bottom: 8px; flex-wrap: wrap">
                    <div class="field-label" style="margin: 0">
                      <ListTree :size="12" style="vertical-align: -2px; margin-right: 4px" />
                      结构化 args CLI 参数（JSON 内的 args 数组）
                    </div>
                    <button class="btn btn-sm" type="button" @click="openFlagPicker('json')">
                      <Terminal :size="12" />
                      <span>从引擎 --help 拾取参数 ({{ cliFlags.length }})</span>
                    </button>
                  </div>

                  <div v-if="flagPickerMode === 'json'" class="flag-picker">
                    <div class="row" style="gap: 6px; margin-bottom: 8px; flex-wrap: wrap">
                      <div class="search-wrap" style="width: 200px; position: relative">
                        <Search :size="12" class="search-ico" />
                        <input v-model="flagQuery" class="input-box search-input mono" placeholder="搜索参数 / 说明..." />
                      </div>
                      <select v-model="flagSectionFilter" class="select-box mono" style="width: 160px">
                        <option value="">全部章节</option>
                        <option v-for="s in cliSections" :key="s" :value="s">{{ s }}</option>
                      </select>
                      <span v-if="cliLoading" class="mono muted" style="font-size: 11px">正在解析 --help ...</span>
                      <span v-else-if="cliVersionText" class="mono muted" style="font-size: 11px">{{ cliVersionText }}</span>
                    </div>
                    <div v-if="cliError" class="mono" style="font-size: 11px; color: var(--warn); margin-bottom: 6px">
                      {{ cliError }}
                    </div>
                    <div class="flag-list">
                      <button
                        v-for="spec in filteredCliFlags"
                        :key="spec.flag"
                        class="flag-item"
                        type="button"
                        @click="insertFlagFromHelp(spec)"
                      >
                        <span class="flag-name mono">{{ spec.flag }}</span>
                        <span v-if="spec.shortFlag" class="flag-short mono">{{ spec.shortFlag }}</span>
                        <span v-if="spec.valueHint" class="tag">{{ spec.valueHint }}</span>
                        <span class="flag-desc">{{ spec.description }}</span>
                        <span v-if="spec.choices.length" class="flag-choices mono">
                          {{ spec.choices.join(" / ") }}
                        </span>
                      </button>
                      <div v-if="!filteredCliFlags.length" class="muted" style="font-size: 11.5px; padding: 8px">
                        未匹配到参数（可先用「应用引擎默认值」绑定引擎后重试）
                      </div>
                    </div>
                  </div>

                  <div class="arg-table">
                    <div v-for="(row, idx) in argRows" :key="idx" class="arg-row">
                      <input
                        class="input-box mono arg-flag"
                        :value="row.flag"
                        placeholder="--flag"
                        @input="updateArgRow(idx, { flag: ($event.target as HTMLInputElement).value })"
                      />
                      <input
                        class="input-box mono arg-val"
                        :value="row.value"
                        :disabled="!row.hasValue"
                        placeholder="value"
                        @input="updateArgRow(idx, { value: ($event.target as HTMLInputElement).value })"
                      />
                      <label class="tp-switch" title="该标志是否带取值">
                        <input
                          type="checkbox"
                          :checked="row.hasValue"
                          @change="updateArgRow(idx, { hasValue: ($event.target as HTMLInputElement).checked })"
                        />
                        <span class="tp-rocker"></span>
                      </label>
                      <button class="jvn-del" type="button" title="删除该参数" @click="removeArgRow(idx)">
                        <Trash2 :size="11" />
                      </button>
                    </div>
                    <div v-if="!argRows.length" class="muted" style="font-size: 11.5px; padding: 6px 2px">
                      当前 JSON 未包含 args 数组，可在下方新增参数或从 --help 拾取。
                    </div>
                  </div>

                  <div class="row" style="gap: 6px; margin-top: 8px; flex-wrap: wrap">
                    <input v-model="newFlagName" class="input-box mono" style="width: 150px" placeholder="--custom-flag" />
                    <input v-model="newFlagValue" class="input-box mono" style="width: 170px" placeholder="取值（可留空）" />
                    <button class="btn btn-sm" type="button" @click="addCustomFlagRow">
                      <Plus :size="12" />
                      <span>添加参数</span>
                    </button>
                    <button class="btn btn-sm" type="button" @click="addArgRow('--verbose', '', false)">
                      <Plus :size="12" />
                      <span>添加布尔标志</span>
                    </button>
                  </div>
                </div>

                <!-- full JSON tree -->
                <div class="glass-sub pad">
                  <div class="row-between" style="margin-bottom: 8px">
                    <div class="field-label" style="margin: 0">
                      <ListTree :size="12" style="vertical-align: -2px; margin-right: 4px" />
                      100% 原始 JSON 全量树 1:1 编辑器
                    </div>
                    <span class="tag">{{ jsonValue ? Object.keys(jsonValue).length : 0 }} 个顶层键</span>
                  </div>
                  <div v-if="jsonValue" class="json-tree oled-screen">
                    <JsonValueNode
                      :model-value="jsonValue"
                      label=""
                      :depth="0"
                      :path-hint="true"
                      @update:model-value="onJsonTreeUpdate"
                    />
                  </div>
                  <div v-else class="muted" style="font-size: 12px; padding: 10px">
                    尚未绑定 JSON 配置。选择或新建路径后即可 1:1 编辑引擎全部参数。
                  </div>
                </div>
              </section>

              <!-- ============================== TAB: CMD ===================== -->
              <section v-else-if="activeTab === 'cmd'" class="tab-pane">
                <div class="glass-sub pad">
                  <div class="row-between" style="margin-bottom: 8px; flex-wrap: wrap">
                    <div class="field-label" style="margin: 0">
                      <Terminal :size="12" style="vertical-align: -2px; margin-right: 4px" />
                      启动命令 cmd（受管本地进程模式）
                    </div>
                    <button class="btn btn-sm" type="button" @click="openFlagPicker('cmd')">
                      <Terminal :size="12" />
                      <span>从引擎 --help 插入标志 ({{ cliFlags.length }})</span>
                    </button>
                  </div>

                  <div v-if="flagPickerMode === 'cmd'" class="flag-picker">
                    <div class="row" style="gap: 6px; margin-bottom: 8px; flex-wrap: wrap">
                      <div class="search-wrap" style="width: 200px; position: relative">
                        <Search :size="12" class="search-ico" />
                        <input v-model="flagQuery" class="input-box search-input mono" placeholder="搜索参数 / 说明..." />
                      </div>
                      <select v-model="flagSectionFilter" class="select-box mono" style="width: 160px">
                        <option value="">全部章节</option>
                        <option v-for="s in cliSections" :key="s" :value="s">{{ s }}</option>
                      </select>
                      <span v-if="cliVersionText" class="mono muted" style="font-size: 11px">{{ cliVersionText }}</span>
                    </div>
                    <div class="flag-list">
                      <button
                        v-for="spec in filteredCliFlags"
                        :key="spec.flag"
                        class="flag-item"
                        type="button"
                        @click="insertFlagFromHelp(spec)"
                      >
                        <span class="flag-name mono">{{ spec.flag }}</span>
                        <span v-if="spec.shortFlag" class="flag-short mono">{{ spec.shortFlag }}</span>
                        <span v-if="spec.valueHint" class="tag">{{ spec.valueHint }}</span>
                        <span class="flag-desc">{{ spec.description }}</span>
                      </button>
                      <div v-if="!filteredCliFlags.length" class="muted" style="font-size: 11.5px; padding: 8px">
                        未匹配到参数
                      </div>
                    </div>
                  </div>

                  <div class="field" style="margin-top: 6px">
                    <div class="field-label">cmd（支持多行，YAML 会写成块标量）</div>
                    <textarea
                      v-model="draft.cmd"
                      class="textarea-box mono"
                      rows="7"
                      :disabled="draft.integrationMode === 'proxy'"
                      placeholder='"./runtime/llama-server" -m "./models/model.gguf" --port ${PORT}'
                    ></textarea>
                    <div v-if="draft.integrationMode === 'proxy'" class="muted" style="font-size: 11px; margin-top: 4px">
                      当前为外部端口代理模式，cmd 会被移除。切换回受管模式后可编辑。
                    </div>
                  </div>

                  <div class="field" style="margin-top: 10px">
                    <div class="field-label">停止命令 cmdStop（可选）</div>
                    <textarea v-model="draft.cmdStop" class="textarea-box mono" rows="2" placeholder="可选：优雅停止脚本"></textarea>
                  </div>

                  <div v-if="cmdPreviewTokens.length" class="oled-screen" style="margin-top: 10px; max-height: 96px; overflow: auto">
                    <div class="mono" style="font-size: 11px; line-height: 1.7; word-break: break-all">
                      <span v-for="(tok, i) in cmdPreviewTokens" :key="i" class="cmd-token">{{ tok }}</span>
                    </div>
                  </div>
                </div>

                <div class="glass-sub pad">
                  <div class="row-between" style="margin-bottom: 8px; flex-wrap: wrap">
                    <div class="field-label" style="margin: 0">环境变量 env</div>
                    <div class="row" style="gap: 6px">
                      <button class="btn btn-sm" type="button" @click="applyEngineEnvDefaults">
                        <Sparkles :size="12" />
                        <span>补入引擎默认 env</span>
                      </button>
                      <button class="btn btn-sm" type="button" @click="addEnvRow">
                        <Plus :size="12" />
                        <span>添加变量</span>
                      </button>
                    </div>
                  </div>
                  <div v-for="(row, idx) in draft.env" :key="idx" class="env-row">
                    <input v-model="row.key" class="input-box mono" placeholder="KEY" />
                    <input v-model="row.value" class="input-box mono" placeholder="VALUE" />
                    <button class="jvn-del" type="button" title="删除" @click="removeEnvRow(idx)">
                      <Trash2 :size="11" />
                    </button>
                  </div>
                  <div v-if="!draft.env.length" class="muted" style="font-size: 11.5px; padding: 6px 2px">
                    暂无环境变量。YAML 中会以 ["KEY=VALUE"] 字符串数组写入。
                  </div>
                </div>
              </section>

              <!-- ============================= TAB: PREVIEW ================== -->
              <section v-else class="tab-pane">
                <div v-if="validateError" class="modal-error">
                  <AlertTriangle :size="14" />
                  <span class="selectable">{{ validateError }}</span>
                </div>

                <div class="preview-grid">
                  <div class="glass-sub pad">
                    <div class="row-between" style="margin-bottom: 6px">
                      <div class="field-label" style="margin: 0">引擎 JSON 预览</div>
                      <span class="tag mono">{{ jsonPath || "未绑定" }}</span>
                    </div>
                    <pre class="oled-screen preview-pre selectable">{{ jsonPreview || "（无 JSON 绑定）" }}</pre>
                  </div>
                  <div class="glass-sub pad">
                    <div class="row-between" style="margin-bottom: 6px">
                      <div class="field-label" style="margin: 0">gateway.yaml 片段预览</div>
                      <span class="tag mono">models → {{ draft.id || "未命名" }}</span>
                    </div>
                    <pre class="oled-screen preview-pre selectable">{{ yamlSnippet }}</pre>
                  </div>
                </div>

                <div class="glass-sub pad">
                  <div class="mono muted" style="font-size: 11px; line-height: 1.9">
                    <div>1. 若 JSON 有改动，先以 indent=1 写入 <span style="color: var(--accent-2)">{{ jsonPath || "（未绑定）" }}</span></div>
                    <div>2. 再通过 AST 更新 gateway.yaml（保留全部注释与未改动模型）</div>
                    <div>3. 最后交由 <span style="color: var(--accent)">TensorPortal 原生配置校验器</span> 原子校验并热重载</div>
                  </div>
                </div>

                <div v-if="mode === 'edit'" class="glass-sub pad danger-zone">
                  <div class="row-between" style="flex-wrap: wrap">
                    <div>
                      <div class="field-label" style="margin: 0">危险操作</div>
                      <div class="muted" style="font-size: 11.5px; margin-top: 3px">
                        从 gateway.yaml 中彻底删除该模型条目（同时从 gpu-exclusive 组移除）。
                      </div>
                    </div>
                    <div class="row" style="gap: 8px">
                      <template v-if="!confirmDelete">
                        <button class="btn btn-sm btn-danger" type="button" @click="confirmDelete = true">
                          <Trash2 :size="12" />
                          <span>删除模型</span>
                        </button>
                      </template>
                      <template v-else>
                        <span class="mono" style="font-size: 11.5px; color: #fca5a5">确认删除 {{ draft.id }} ?</span>
                        <button class="btn btn-sm btn-ghost" type="button" @click="confirmDelete = false">取消</button>
                        <button class="btn btn-sm btn-danger" type="button" :disabled="saving" @click="handleDelete">
                          确认删除
                        </button>
                      </template>
                    </div>
                  </div>
                </div>
              </section>
            </template>
          </div>

          <!-- Footer -->
          <footer class="tp-modal-foot">
            <div class="row mono muted" style="font-size: 10.5px; gap: 10px">
              <span>{{ isTauriRuntime ? "TAURI 实时配置" : "浏览器预览模式" }}</span>
              <span>·</span>
              <span>{{ mode === "edit" ? `编辑 ${originalId || draft.id}` : mode === "clone" ? "克隆自原模型" : "新建模型" }}</span>
            </div>
            <div class="row" style="gap: 8px">
              <button class="btn btn-ghost" type="button" :disabled="saving" @click="requestClose">取消</button>
              <button class="tactile-btn is-primary" type="button" :disabled="!canSave" @click="handleSave">
                <Save :size="14" />
                <span>{{ saving ? "校验写入中..." : "校验并保存" }}</span>
              </button>
            </div>
          </footer>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.tp-modal-overlay {
  position: fixed;
  inset: 0;
  z-index: 900;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 24px;
  background: rgba(4, 8, 15, 0.62);
  backdrop-filter: blur(6px);
}

.tp-modal {
  width: min(1180px, 100%);
  max-height: min(92vh, 940px);
  display: flex;
  flex-direction: column;
  min-height: 0;
  overflow: hidden;
  box-shadow: 0 28px 80px rgba(0, 0, 0, 0.55), inset 0 1px 0 var(--panel-highlight);
}

.tp-modal-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 12px 16px;
  border-bottom: 1px solid var(--panel-border);
  flex-shrink: 0;
}

.modal-mark {
  width: 32px;
  height: 32px;
  border-radius: calc(var(--panel-radius) + 1px);
  display: grid;
  place-items: center;
  background: var(--panel-recess);
  border: 1px solid var(--panel-border);
  color: var(--accent);
  flex-shrink: 0;
}

.modal-eyebrow {
  font-family: var(--font-mono);
  font-size: 9.5px;
  letter-spacing: 0.09em;
  text-transform: uppercase;
  color: var(--accent);
}

.modal-title {
  font-size: 15px;
  font-weight: 700;
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 1px;
}

.modal-id {
  font-size: 11.5px;
  color: var(--text-dim);
  font-weight: 500;
  max-width: 260px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.icon-close {
  appearance: none;
  border: 1px solid var(--panel-border);
  background: var(--panel-recess);
  color: var(--muted);
  border-radius: 6px;
  width: 26px;
  height: 26px;
  display: grid;
  place-items: center;
  cursor: pointer;
}

.icon-close:hover {
  color: var(--accent);
  border-color: var(--accent-border);
}

.modal-tabs {
  display: flex;
  gap: 6px;
  padding: 9px 16px;
  border-bottom: 1px solid var(--panel-border);
  flex-wrap: wrap;
  flex-shrink: 0;
  background: rgba(0, 0, 0, 0.10);
}

.modal-tab {
  display: inline-flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 0;
  line-height: 1.25;
  border-radius: 8px;
  padding: 5px 12px;
}

.modal-tab-hint {
  font-family: var(--font-mono);
  font-size: 9px;
  color: var(--text-dim);
  font-weight: 500;
}

.modal-tab.is-active .modal-tab-hint {
  color: var(--accent);
}

.modal-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 14px 16px 18px;
}

.tab-pane {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.modal-loading {
  display: flex;
  align-items: center;
  gap: 8px;
  justify-content: center;
  padding: 48px 0;
  color: var(--muted);
  font-size: 12px;
}

.spin {
  animation: tpSpin 0.9s linear infinite;
}

@keyframes tpSpin {
  to {
    transform: rotate(360deg);
  }
}

.modal-error {
  display: flex;
  align-items: flex-start;
  gap: 7px;
  padding: 8px 11px;
  border-radius: var(--panel-radius);
  background: var(--danger-soft);
  border: 1px solid rgba(239, 68, 68, 0.42);
  color: #fca5a5;
  font-size: 11.5px;
  font-family: var(--font-mono);
  line-height: 1.55;
}

:root[data-theme="daylight"] .modal-error,
:root[data-theme="ceramic-arch"] .modal-error {
  color: #b91c1c;
}

.pad {
  padding: 12px 14px;
}

.field {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
}

.field-label {
  font-size: 11px;
  font-weight: 600;
  color: var(--muted);
  letter-spacing: 0.01em;
}

.meta-grid {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 10px;
}

@media (max-width: 980px) {
  .meta-grid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}

.search-wrap {
  position: relative;
}

.search-ico {
  position: absolute;
  left: 9px;
  top: 50%;
  transform: translateY(-50%);
  color: var(--muted);
  pointer-events: none;
}

.search-input {
  padding: 4px 9px 4px 26px;
  font-size: 11px;
  border-radius: 999px;
}

.flag-picker {
  border: 1px solid var(--panel-border);
  border-radius: var(--panel-radius);
  background: var(--panel-recess);
  padding: 9px 10px;
  margin-bottom: 10px;
}

.flag-list {
  max-height: 210px;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.flag-item {
  appearance: none;
  display: flex;
  align-items: center;
  gap: 7px;
  width: 100%;
  text-align: left;
  border: 1px solid transparent;
  background: transparent;
  color: var(--text-soft);
  border-radius: 5px;
  padding: 4px 7px;
  cursor: pointer;
  font-size: 11px;
  min-width: 0;
}

.flag-item:hover {
  background: var(--accent-soft);
  border-color: var(--accent-border);
}

.flag-name {
  color: var(--accent);
  font-size: 11px;
  font-weight: 600;
  flex-shrink: 0;
  min-width: 130px;
}

.flag-short {
  font-size: 10px;
  color: var(--text-dim);
  flex-shrink: 0;
}

.flag-desc {
  color: var(--muted);
  font-size: 10.5px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  flex: 1;
  min-width: 0;
}

.flag-choices {
  font-size: 10px;
  color: var(--accent-2);
  flex-shrink: 0;
  max-width: 200px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.arg-table {
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.arg-row {
  display: flex;
  align-items: center;
  gap: 6px;
}

.arg-flag {
  flex: 0 1 220px;
  min-width: 120px;
  font-size: 11px;
}

.arg-val {
  flex: 1;
  min-width: 100px;
  font-size: 11px;
}

.arg-val:disabled {
  opacity: 0.42;
}

.jvn-del {
  appearance: none;
  border: 1px solid var(--panel-border);
  background: var(--panel-recess);
  color: var(--muted);
  border-radius: 5px;
  width: 22px;
  height: 22px;
  display: grid;
  place-items: center;
  cursor: pointer;
  flex-shrink: 0;
}

.jvn-del:hover {
  color: #fca5a5;
  border-color: rgba(239, 68, 68, 0.45);
}

.env-row {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-bottom: 5px;
}

.env-row .input-box {
  font-size: 11px;
}

.json-tree {
  max-height: 420px;
  overflow: auto;
  padding: 8px 10px;
}

.cmd-token::after {
  content: " ";
}

.cmd-token {
  display: inline-block;
  white-space: pre;
  padding: 0 1px;
  color: var(--accent-2);
}

.preview-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 12px;
}

@media (max-width: 980px) {
  .preview-grid {
    grid-template-columns: 1fr;
  }
}

.preview-pre {
  margin: 0;
  max-height: 320px;
  overflow: auto;
  white-space: pre;
  font-size: 11px;
  line-height: 1.65;
}

.danger-zone {
  border-color: rgba(239, 68, 68, 0.32);
}

.tp-modal-foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 10px 16px;
  border-top: 1px solid var(--panel-border);
  flex-shrink: 0;
  background: rgba(0, 0, 0, 0.12);
  flex-wrap: wrap;
}

.tp-modal-enter-active,
.tp-modal-leave-active {
  transition: opacity 180ms ease;
}

.tp-modal-enter-from,
.tp-modal-leave-to {
  opacity: 0;
}

.tp-modal-enter-active .tp-modal,
.tp-modal-leave-active .tp-modal {
  transition: transform 220ms var(--ease-out), opacity 180ms ease;
}

.tp-modal-enter-from .tp-modal,
.tp-modal-leave-to .tp-modal {
  transform: translateY(10px) scale(0.99);
  opacity: 0;
}

@media (max-width: 820px) {
  .grid-2,
  .grid-3 {
    grid-template-columns: 1fr;
  }
}
</style>
