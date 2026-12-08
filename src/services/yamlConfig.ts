import { parseDocument, isMap, isScalar, isSeq, YAMLMap, YAMLSeq } from "yaml";
import type { ModelYamlDraft } from "../types";

/* ============================================================================
 * Low-level node helpers — everything works on real YAML AST nodes so that
 * existing comments (top-level banners, `# ==========` section dividers,
 * `macros:` block, untouched model entries) survive every edit untouched.
 * ==========================================================================*/

function scalarKeyOf(key: unknown): string {
  if (isScalar(key)) return String(key.value ?? "");
  return String(key ?? "");
}

function mapGet(map: YAMLMap, key: string): unknown {
  const pair = map.items.find((p) => scalarKeyOf(p.key) === key);
  return pair ? (pair.value as unknown) : undefined;
}

function mapHas(map: YAMLMap, key: string): boolean {
  return map.items.some((p) => scalarKeyOf(p.key) === key);
}

function mapDelete(map: YAMLMap, key: string): void {
  const idx = map.items.findIndex((p) => scalarKeyOf(p.key) === key);
  if (idx >= 0) map.items.splice(idx, 1);
}

/** Set (or create) a map key, keeping the pair identity/order/comments intact. */
function mapSet(map: YAMLMap, doc: ReturnType<typeof parseDocument>, key: string, value: unknown): void {
  const pair = map.items.find((p) => scalarKeyOf(p.key) === key);
  const node = doc.createNode(value as never);
  if (pair) {
    pair.value = node as never;
  } else {
    map.add({ key: doc.createNode(key) as never, value: node as never });
  }
}

/** Set only when the incoming value is "meaningful"; delete the key otherwise. */
function mapSetOrDelete(
  map: YAMLMap,
  doc: ReturnType<typeof parseDocument>,
  key: string,
  value: unknown
): void {
  const empty =
    value === undefined ||
    value === null ||
    (typeof value === "string" && value.trim() === "") ||
    (Array.isArray(value) && value.length === 0);
  if (empty) {
    if (mapHas(map, key)) mapDelete(map, key);
    return;
  }
  mapSet(map, doc, key, value);
}

function ensureRootMap(doc: ReturnType<typeof parseDocument>): YAMLMap {
  if (!isMap(doc.contents)) {
    doc.contents = doc.createNode({}) as never;
  }
  return doc.contents as YAMLMap;
}

function ensureModelsMap(doc: ReturnType<typeof parseDocument>): YAMLMap {
  const root = ensureRootMap(doc);
  const current = mapGet(root, "models");
  if (isMap(current)) return current as YAMLMap;
  const created = new YAMLMap();
  mapSet(root, doc, "models", {} as never);
  const fresh = mapGet(root, "models");
  return (isMap(fresh) ? (fresh as YAMLMap) : created) as YAMLMap;
}

function toStringArray(value: unknown): string[] {
  if (Array.isArray(value)) {
    return value.map((v) => (v === null || v === undefined ? "" : String(v)));
  }
  return [];
}

function toNumberOr(value: unknown, fallback: number): number {
  const n = typeof value === "number" ? value : Number(value);
  return Number.isFinite(n) ? n : fallback;
}

/* ============================================================================
 * Gateway YAML parsing
 * ==========================================================================*/

export interface ParsedGatewayYaml {
  macros: Record<string, string>;
  models: Record<string, ModelYamlDraft>;
  globalConfig: Record<string, unknown>;
  gpuExclusiveMembers: string[];
}

const GLOBAL_KEYS = [
  "healthCheckTimeout",
  "globalTTL",
  "unloadTimeout",
  "sendLoadingState",
  "includeAliasesInList",
  "startPort",
  "maxRequestBodyMB",
  "logLevel",
  "metricsMaxInMemory",
  "storeStats",
  "apiKeys",
  "peers",
  "hooks",
  "groups",
] as const;

function parseEnvEntries(raw: unknown): Array<{ key: string; value: string }> {
  const out: Array<{ key: string; value: string }> = [];
  const pushPair = (k: string, v: string) => {
    const key = k.trim();
    if (!key) return;
    out.push({ key, value: String(v ?? "") });
  };

  if (Array.isArray(raw)) {
    for (const item of raw) {
      if (isScalar(item)) {
        pushPair(String(item.value ?? ""), "");
        continue;
      }
      if (typeof item === "string") {
        const eq = item.indexOf("=");
        if (eq >= 0) pushPair(item.slice(0, eq), item.slice(eq + 1));
        else pushPair(item, "");
        continue;
      }
      if (item && typeof item === "object") {
        for (const [k, v] of Object.entries(item as Record<string, unknown>)) {
          pushPair(k, String(v ?? ""));
        }
      }
    }
    return out;
  }

  if (raw && typeof raw === "object") {
    for (const [k, v] of Object.entries(raw as Record<string, unknown>)) {
      pushPair(k, String(v ?? ""));
    }
  }
  return out;
}

function parseCapabilities(raw: unknown): ModelYamlDraft["capabilities"] {
  const caps: ModelYamlDraft["capabilities"] = {};
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return caps;
  const obj = raw as Record<string, unknown>;
  if (obj.context !== undefined) caps.context = toNumberOr(obj.context, 0);
  const inVal = obj.in ?? obj.input;
  const outVal = obj.out ?? obj.output;
  if (Array.isArray(inVal)) caps.in = toStringArray(inVal);
  if (Array.isArray(outVal)) caps.out = toStringArray(outVal);
  if (obj.tools !== undefined) caps.tools = Boolean(obj.tools);
  return caps;
}

function parseMetadata(raw: unknown): ModelYamlDraft["metadata"] {
  const meta: Record<string, unknown> = {};
  if (raw && typeof raw === "object" && !Array.isArray(raw)) {
    for (const [k, v] of Object.entries(raw as Record<string, unknown>)) {
      meta[k] = v;
    }
  }
  return meta as ModelYamlDraft["metadata"];
}

function parseSingleModel(id: string, raw: Record<string, unknown>): ModelYamlDraft {
  const cmd = typeof raw.cmd === "string" ? raw.cmd : "";
  const proxy = typeof raw.proxy === "string" ? raw.proxy : "";
  const cmdStop = typeof raw.cmdStop === "string" ? raw.cmdStop : "";
  return {
    id,
    name: typeof raw.name === "string" ? raw.name : "",
    description: typeof raw.description === "string" ? raw.description : "",
    capabilities: parseCapabilities(raw.capabilities),
    metadata: parseMetadata(raw.metadata),
    env: parseEnvEntries(raw.env),
    integrationMode: proxy && !cmd ? "proxy" : "cmd",
    cmd,
    proxy,
    cmdStop,
    checkEndpoint: typeof raw.checkEndpoint === "string" ? raw.checkEndpoint : "",
    ttl: toNumberOr(raw.ttl, 0),
    gpuExclusive: false,
  };
}

export function parseGatewayYaml(raw: string): ParsedGatewayYaml {
  const result: ParsedGatewayYaml = {
    macros: {},
    models: {},
    globalConfig: {},
    gpuExclusiveMembers: [],
  };

  let js: unknown = null;
  try {
    const doc = parseDocument(raw || "");
    js = doc.toJS();
  } catch {
    return result;
  }
  if (!js || typeof js !== "object") return result;
  const root = js as Record<string, unknown>;

  // macros
  if (root.macros && typeof root.macros === "object" && !Array.isArray(root.macros)) {
    for (const [k, v] of Object.entries(root.macros as Record<string, unknown>)) {
      result.macros[k] = v === null || v === undefined ? "" : String(v);
    }
  }

  // models
  const modelsRaw = root.models;
  if (modelsRaw && typeof modelsRaw === "object" && !Array.isArray(modelsRaw)) {
    for (const [id, value] of Object.entries(modelsRaw as Record<string, unknown>)) {
      if (value && typeof value === "object" && !Array.isArray(value)) {
        result.models[id] = parseSingleModel(id, value as Record<string, unknown>);
      }
    }
  }

  // global config (everything but models / macros / routing groups)
  for (const key of GLOBAL_KEYS) {
    if (root[key] !== undefined) result.globalConfig[key] = root[key];
  }
  for (const [k, v] of Object.entries(root)) {
    if (k === "models" || k === "macros" || k === "routing") continue;
    if (!(k in result.globalConfig)) result.globalConfig[k] = v;
  }

  // routing.router.settings.groups.gpu-exclusive.members
  try {
    const routing = root.routing as Record<string, unknown> | undefined;
    const router = routing?.router as Record<string, unknown> | undefined;
    const settings = router?.settings as Record<string, unknown> | undefined;
    const groups = settings?.groups as Record<string, unknown> | undefined;
    const gpuExclusive = groups?.["gpu-exclusive"] as Record<string, unknown> | undefined;
    const members = gpuExclusive?.members;
    result.gpuExclusiveMembers = toStringArray(members);
  } catch {
    result.gpuExclusiveMembers = [];
  }

  // mark gpuExclusive on models
  for (const id of result.gpuExclusiveMembers) {
    if (result.models[id]) result.models[id].gpuExclusive = true;
  }

  // globalConfig mirror for groups (used by the global settings panel)
  try {
    const routing = root.routing as Record<string, unknown> | undefined;
    const router = routing?.router as Record<string, unknown> | undefined;
    const settings = router?.settings as Record<string, unknown> | undefined;
    if (settings?.groups && result.globalConfig.groups === undefined) {
      result.globalConfig.groups = settings.groups;
    }
  } catch {
    /* noop */
  }

  return result;
}

/* ============================================================================
 * GPU-exclusive group maintenance
 * ==========================================================================*/

const GPU_MEMBERS_PATH = ["routing", "router", "settings", "groups", "gpu-exclusive", "members"];

function readGpuMembers(doc: ReturnType<typeof parseDocument>): string[] {
  try {
    const found = doc.getIn(GPU_MEMBERS_PATH);
    return toStringArray(found);
  } catch {
    return [];
  }
}

function writeGpuMembers(doc: ReturnType<typeof parseDocument>, members: string[]): void {
  try {
    doc.setIn(GPU_MEMBERS_PATH, members);
  } catch {
    /* routing tree not writable — ignore silently */
  }
}

function syncGpuMembers(
  doc: ReturnType<typeof parseDocument>,
  modelId: string,
  exclusive: boolean,
  originalId?: string
): void {
  const members = readGpuMembers(doc);
  const cleaned = members.filter((m) => m !== modelId && (!originalId || m !== originalId));
  if (exclusive && modelId) cleaned.push(modelId);
  const sameLength = cleaned.length === members.length;
  const identical = sameLength && cleaned.every((m, i) => m === members[i]);
  if (identical) return;
  writeGpuMembers(doc, cleaned);
}

/* ============================================================================
 * Upsert / delete model entries
 * ==========================================================================*/

function envToYamlStrings(env: Array<{ key: string; value: string }>): string[] {
  return env
    .filter((e) => e.key.trim())
    .map((e) => `${e.key.trim()}=${e.value}`);
}

function normalizeCmd(cmd: string): string {
  return (cmd || "").replace(/\r\n/g, "\n").replace(/\s+$/, "");
}

export function upsertModelInGatewayYaml(
  raw: string,
  draft: ModelYamlDraft,
  originalId?: string
): string {
  const doc = parseDocument(raw || "models:\n");
  const models = ensureModelsMap(doc);
  const targetId = (draft.id || "").trim();

  let modelNode = mapGet(models, targetId);
  if (!isMap(modelNode) && originalId && originalId !== targetId) {
    const previous = mapGet(models, originalId);
    if (isMap(previous)) {
      mapDelete(models, originalId);
      mapSet(models, doc, targetId, previous as never);
      modelNode = mapGet(models, targetId);
    }
  }
  if (!isMap(modelNode)) {
    mapSet(models, doc, targetId, {} as never);
    modelNode = mapGet(models, targetId);
  }
  const node = modelNode as YAMLMap;

  mapSetOrDelete(node, doc, "name", draft.name.trim());
  mapSetOrDelete(node, doc, "description", draft.description.trim());

  // capabilities
  const caps = draft.capabilities || {};
  const capsObj: Record<string, unknown> = {};
  if (typeof caps.context === "number" && caps.context > 0) capsObj.context = caps.context;
  if (Array.isArray(caps.in) && caps.in.length) capsObj.in = caps.in.filter(Boolean);
  if (Array.isArray(caps.out) && caps.out.length) capsObj.out = caps.out.filter(Boolean);
  if (caps.tools) capsObj.tools = true;
  mapSetOrDelete(node, doc, "capabilities", Object.keys(capsObj).length ? capsObj : undefined);

  // metadata (keep any extra keys the user added through the JSON-ish tree)
  const metaObj: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(draft.metadata || {})) {
    if (v === undefined || v === null || v === "") continue;
    if (Array.isArray(v) && v.length === 0) continue;
    metaObj[k] = v;
  }
  mapSetOrDelete(node, doc, "metadata", Object.keys(metaObj).length ? metaObj : undefined);

  // env
  const envStrings = envToYamlStrings(draft.env || []);
  mapSetOrDelete(node, doc, "env", envStrings.length ? envStrings : undefined);

  // integration mode
  const cmd = normalizeCmd(draft.cmd);
  const proxy = (draft.proxy || "").trim();
  if (draft.integrationMode === "proxy") {
    if (mapHas(node, "cmd")) mapDelete(node, "cmd");
    if (mapHas(node, "cmdStop")) mapDelete(node, "cmdStop");
    mapSetOrDelete(node, doc, "proxy", proxy || "http://127.0.0.1:8080");
  } else {
    if (mapHas(node, "proxy")) mapDelete(node, "proxy");
    mapSetOrDelete(node, doc, "cmd", cmd);
    mapSetOrDelete(node, doc, "cmdStop", normalizeCmd(draft.cmdStop));
  }

  mapSetOrDelete(node, doc, "checkEndpoint", (draft.checkEndpoint || "").trim());
  if (typeof draft.ttl === "number" && draft.ttl > 0) {
    mapSet(node, doc, "ttl", draft.ttl);
  } else if (mapHas(node, "ttl")) {
    mapDelete(node, "ttl");
  }

  syncGpuMembers(doc, targetId, Boolean(draft.gpuExclusive), originalId);
  if (originalId && originalId !== targetId) {
    // ensure a rename also cleans the group from its previous name
    syncGpuMembers(doc, targetId, Boolean(draft.gpuExclusive));
  }

  return doc.toString({ lineWidth: 0 });
}

export function deleteModelFromGatewayYaml(raw: string, modelId: string): string {
  const doc = parseDocument(raw || "models:\n");
  const root = ensureRootMap(doc);
  const models = mapGet(root, "models");
  if (isMap(models)) {
    mapDelete(models as YAMLMap, modelId);
  }
  const members = readGpuMembers(doc).filter((m) => m !== modelId);
  writeGpuMembers(doc, members);
  return doc.toString({ lineWidth: 0 });
}

/* ============================================================================
 * Global gateway settings (pure GUI)
 * ==========================================================================*/

export interface GlobalGatewayPatch {
  healthCheckTimeout?: number;
  globalTTL?: number;
  unloadTimeout?: number;
  startPort?: number;
  sendLoadingState?: boolean;
  includeAliasesInList?: boolean;
  maxRequestBodyMB?: number;
  macros?: Record<string, string>;
}

export function updateGlobalGatewayYaml(raw: string, patch: GlobalGatewayPatch): string {
  const doc = parseDocument(raw || "models:\n");
  const root = ensureRootMap(doc);

  const numericKeys: Array<keyof GlobalGatewayPatch> = [
    "healthCheckTimeout",
    "globalTTL",
    "unloadTimeout",
    "startPort",
    "maxRequestBodyMB",
  ];
  for (const key of numericKeys) {
    const value = patch[key];
    if (typeof value === "number" && Number.isFinite(value)) {
      mapSet(root, doc, key as string, value);
    }
  }
  const boolKeys: Array<keyof GlobalGatewayPatch> = ["sendLoadingState", "includeAliasesInList"];
  for (const key of boolKeys) {
    const value = patch[key];
    if (typeof value === "boolean") {
      mapSet(root, doc, key as string, value);
    }
  }

  if (patch.macros) {
    const existing = mapGet(root, "macros");
    if (!isMap(existing)) {
      mapSet(root, doc, "macros", {} as never);
    }
    const macrosNode = mapGet(root, "macros");
    if (isMap(macrosNode)) {
      for (const [k, v] of Object.entries(patch.macros)) {
        if (v === undefined) continue;
        mapSet(macrosNode as YAMLMap, doc, k, v);
      }
    }
  }

  return doc.toString({ lineWidth: 0 });
}

/* ============================================================================
 * Command line helpers — keep GUI <-> CLI in perfect sync
 * ==========================================================================*/

function unquoteToken(token: string): string {
  const t = token.trim();
  if (t.length >= 2) {
    const first = t[0];
    const last = t[t.length - 1];
    if ((first === '"' && last === '"') || (first === "'" && last === "'")) {
      return t.slice(1, -1);
    }
  }
  return t;
}

export function quoteIfNeeded(value: string): string {
  const v = value ?? "";
  if (!v) return '""';
  if (/[\s"']/.test(v)) return `"${v.replace(/"/g, '\\"')}"`;
  return v;
}

export function tokenizeCommand(cmd: string): string[][] {
  const lines = (cmd || "").replace(/\r\n/g, "\n").split("\n");
  const out: string[][] = [];
  for (const line of lines) {
    const tokens: string[] = [];
    let cur = "";
    let quote: string | null = null;
    let active = false;
    for (let i = 0; i < line.length; i++) {
      const ch = line[i];
      if (quote) {
        cur += ch;
        if (ch === quote) quote = null;
        continue;
      }
      if (ch === '"' || ch === "'") {
        quote = ch;
        cur += ch;
        active = true;
        continue;
      }
      if (ch === " " || ch === "\t") {
        if (active) {
          tokens.push(cur);
          cur = "";
          active = false;
        }
        continue;
      }
      cur += ch;
      active = true;
    }
    if (active) tokens.push(cur);
    if (tokens.length) out.push(tokens);
  }
  return out;
}

export function isFlagToken(token: string): boolean {
  const t = unquoteToken(token);
  if (!t.startsWith("-")) return false;
  if (/^--?\d/.test(t)) return false; // negative number, not a flag
  return /^--?[A-Za-z_]/.test(t);
}

export interface ParsedCmdStructure {
  executable: string;
  args: string[];
  tokens: string[];
  multiline: boolean;
}

export function parseCmdToStructure(cmd: string): ParsedCmdStructure {
  const lines = tokenizeCommand(cmd);
  const flat = lines.flat();
  const executable = flat.length ? unquoteToken(flat[0]) : "";
  const args = flat.slice(1).map((t) => unquoteToken(t));
  return { executable, args, tokens: flat, multiline: lines.length > 1 };
}

export function detectJsonConfigPathFromCmd(cmd: string): string {
  if (!cmd) return "";
  const tokens = tokenizeCommand(cmd).flat();
  for (let i = 0; i < tokens.length; i++) {
    const tok = tokens[i];
    const raw = unquoteToken(tok);
    if (raw === "--config" || raw === "-c" || raw === "--config-file") {
      const next = tokens[i + 1];
      if (next !== undefined && !isFlagToken(next)) return unquoteToken(next);
    }
    const eq = raw.indexOf("=");
    if (eq > 0) {
      const name = raw.slice(0, eq);
      if (name === "--config" || name === "-c" || name === "--config-file") {
        return raw.slice(eq + 1);
      }
    }
  }
  return "";
}

export interface CliArgEntry {
  flag: string;
  value: string;
  hasValue: boolean;
}

export function parseArgsArrayToFlags(args: string[]): CliArgEntry[] {
  const out: CliArgEntry[] = [];
  const list = Array.isArray(args) ? args.map((a) => String(a ?? "")) : [];
  for (let i = 0; i < list.length; i++) {
    const token = list[i];
    if (isFlagToken(token)) {
      const eq = unquoteToken(token).indexOf("=");
      if (eq > 0 && unquoteToken(token).startsWith("--")) {
        const raw = unquoteToken(token);
        out.push({ flag: raw.slice(0, eq), value: raw.slice(eq + 1), hasValue: true });
        continue;
      }
      const next = list[i + 1];
      if (next !== undefined && !isFlagToken(next)) {
        out.push({ flag: unquoteToken(token), value: unquoteToken(next), hasValue: true });
        i++;
      } else {
        out.push({ flag: unquoteToken(token), value: "", hasValue: false });
      }
      continue;
    }
    // Lone positional token — keep it faithfully as a value row.
    out.push({ flag: "", value: unquoteToken(token), hasValue: true });
  }
  return out;
}

export function flagsToArgsArray(entries: CliArgEntry[]): string[] {
  const out: string[] = [];
  for (const entry of entries || []) {
    const flag = (entry.flag || "").trim();
    if (!flag) {
      if ((entry.value || "").trim() !== "") out.push(entry.value);
      continue;
    }
    out.push(flag);
    if (entry.hasValue && entry.value !== "") out.push(entry.value);
  }
  return out;
}

export function applyCliFlagToCmd(cmd: string, flag: string, value?: string): string {
  const target = (flag || "").trim();
  if (!target) return cmd;
  const lines = tokenizeCommand(cmd);
  const hasValue = value !== undefined && value !== null && value !== "";
  let placed = false;

  for (const tokens of lines) {
    for (let i = 0; i < tokens.length; i++) {
      const raw = unquoteToken(tokens[i]);
      const eq = raw.indexOf("=");
      const name = eq > 0 ? raw.slice(0, eq) : raw;
      if (name !== target) continue;

      if (eq > 0 && raw.startsWith("--")) {
        if (hasValue) tokens[i] = `${target}=${quoteIfNeeded(String(value))}`;
        else tokens.splice(i, 1);
      } else if (hasValue) {
        const next = tokens[i + 1];
        if (next !== undefined && !isFlagToken(next)) {
          tokens[i + 1] = quoteIfNeeded(String(value));
        } else {
          tokens.splice(i + 1, 0, quoteIfNeeded(String(value)));
        }
      } else {
        const next = tokens[i + 1];
        const removeCount = next !== undefined && !isFlagToken(next) ? 2 : 1;
        tokens.splice(i, removeCount);
      }
      placed = true;
      break;
    }
    if (placed) break;
  }

  if (!placed) {
    if (lines.length === 0) lines.push([]);
    const last = lines[lines.length - 1];
    last.push(target);
    if (hasValue) last.push(quoteIfNeeded(String(value)));
  }

  return lines.map((tokens) => tokens.join(" ")).join("\n");
}

/* ============================================================================
 * Description <-> reasoning-effort helpers
 * ==========================================================================*/

export function parseEffortsFromDescription(desc: string): string[] {
  const clean = (desc || "").replace(/\[Self-Quant\]/gi, "").trim();
  if (!clean) return [];
  const parts = clean.split("-");
  const tail = parts.length >= 3 ? parts.slice(2).join("-") : clean;
  return tail
    .split("/")
    .map((s) => s.trim())
    .filter(Boolean);
}

export function stripSelfQuantTag(desc: string): boolean {
  return /\[Self-Quant\]/i.test(desc || "");
}

export function buildDescriptionWithEfforts(
  prefix: string,
  efforts: string[],
  selfQuant: boolean
): string {
  const head = (prefix || "").trim().replace(/\[Self-Quant\]/gi, "").trim();
  const tail = (efforts || []).map((e) => e.trim()).filter(Boolean).join("/");
  const core = [head, tail].filter(Boolean).join("-");
  return selfQuant ? `${core} [Self-Quant]`.trim() : core.trim();
}

export function descriptionPrefixOf(desc: string): string {
  const efforts = parseEffortsFromDescription(desc);
  const clean = (desc || "").replace(/\[Self-Quant\]/gi, "").trim();
  if (!efforts.length) return clean;
  const tail = efforts.join("/");
  if (clean.endsWith(tail)) {
    return clean.slice(0, clean.length - tail.length).replace(/-+$/, "").trim();
  }
  return clean;
}

/* ============================================================================
 * Preview helpers
 * ==========================================================================*/

export function buildModelYamlSnippet(draft: ModelYamlDraft, originalId?: string): string {
  const base = "models:\n  __placeholder__: {}\n";
  const updated = upsertModelInGatewayYaml(base, draft, originalId === "__placeholder__" ? undefined : "__placeholder__");
  // Drop the placeholder entry from the snippet preview.
  const doc = parseDocument(updated);
  const root = ensureRootMap(doc);
  const models = mapGet(root, "models");
  if (isMap(models)) {
    const target = mapGet(models as YAMLMap, "__placeholder__");
    if (target !== undefined) mapDelete(models as YAMLMap, "__placeholder__");
  }
  return doc.toString({ lineWidth: 0 });
}

export function isYamlSeqNode(value: unknown): value is YAMLSeq {
  return isSeq(value);
}
