export type ThemePreset =
  | "obsidian"
  | "liquid-glass"
  | "aurora"
  | "daylight"
  | "swiss-optical"
  | "liquid-mercury"
  | "studio-console"
  | "ceramic-arch";
export type WindowMaterial = "solid" | "mica" | "acrylic" | "tabbed";
export type MotionLevel = "rich" | "subtle" | "reduced";
export type TabId = "models" | "monitor" | "playground" | "extensions" | "logs" | "settings";

export interface GatewaySettings {
  configPath: string;
  listenAddr: string;
  autoStartGateway: boolean;
  closeToTray: boolean;
}

export interface AppearanceSettings {
  theme: ThemePreset;
  material: WindowMaterial;
  accentColor: string;
  glassOpacity: number;
  blurPx: number;
  wallpaperPath: string;
  wallpaperOpacity: number;
  wallpaperBlur: number;
  artBackdrop: boolean;
  motionLevel: MotionLevel;
  compactDensity: boolean;
}

/* ============================================================================
 * Unified Engine Registry (Single Source of Truth)
 * ==========================================================================*/

export type CapabilityCategory =
  | "text"
  | "translate"
  | "vision"
  | "asr"
  | "asr-stream"
  | "tts"
  | "image"
  | "video"
  | "embedding"
  | "custom";

export type CapabilityProbeMethod = "GET" | "POST" | "OPTIONS" | "WS" | "MODELS" | "CLI" | "MANUAL";

export type CapabilityStatus = "unknown" | "confirmed" | "failed" | "manual";

export interface EngineCapability {
  id: string;
  name: string;
  category: string;
  endpointPath: string;
  probeMethod: CapabilityProbeMethod;
  probePayload: string;
  confirmed: boolean;
  status: CapabilityStatus;
  evidence: string;
  lastCheckedAt: string;
}

export interface VersionPartSpec {
  label?: string;
  kind: "exe-cli" | "text-file" | "json-field" | "dir-semver";
  path?: string;
  pointer?: string;
  prefix?: string;
  semver?: boolean;
  optional?: boolean;
}

export interface EngineDiscoverySpec {
  dirGlob?: string;
  exeCandidates?: string[];
  wrapperCandidates?: string[];
  configDir?: string;
  versionParts?: VersionPartSpec[];
}

export interface CapabilityProbeRecord {
  id: string;
  confirmed: boolean;
  status: CapabilityStatus;
  evidence: string;
  lastCheckedAt: string;
}

export interface BackendEngine {
  id: string;
  name: string;
  engineFamily: string;
  version: string;
  integrationMode: "managed-process" | "external-port";
  configStyle: "json-config" | "cli-args" | "external-api";
  discovery?: EngineDiscoverySpec;
  executablePath: string;
  wrapperScriptPath: string;
  workingDir: string;
  configDir: string;
  baseUrl: string;
  healthPath: string;
  modelsPath: string;
  helpFlag: string;
  versionFlag: string;
  defaultCheckEndpoint: string;
  cmdTemplate: string;
  envDefaults: Record<string, string>;
  capabilities: EngineCapability[];
  enabled: boolean;
  notes: string;
}

export type EngineSource = "registry" | "auto-scanned";
export type EngineHealthStatus = "ready" | "disabled" | "binary_missing";

export interface UnifiedEngineInfo extends BackendEngine {
  source: EngineSource;
  binaryExists: boolean;
  status: EngineHealthStatus;
  boundModels: string[];
}

export type ModelBindingStatus =
  | "ready"
  | "unbound"
  | "missing"
  | "disabled"
  | "binary_missing"
  | "mismatch";

export interface ModelEngineBinding {
  engineId: string;
  engineName: string;
  engineFamily: string;
  engineVersion: string;
  status: ModelBindingStatus;
  error: string | null;
}

export interface CliFlagSpec {
  flag: string;
  shortFlag: string | null;
  valueHint: string | null;
  choices: string[];
  isBoolean: boolean;
  defaultValue: string | null;
  section: string;
  description: string;
}

export interface EngineIntrospectionResult {
  ok: boolean;
  versionText: string;
  rawHelp: string;
  flags: CliFlagSpec[];
  error: string | null;
}

export interface CapabilityCheckResult {
  capabilityId: string;
  status: CapabilityStatus;
  confirmed: boolean;
  latencyMs: number;
  httpStatus: number;
  evidence: string;
  error: string | null;
  checkedAt: string;
}

export interface EngineProbeReport {
  engineId: string;
  online: boolean;
  latencyMs: number;
  healthStatus: number;
  detectedVersion: string;
  discoveredModels: string[];
  snippet: string;
  error: string | null;
  capabilityResults: CapabilityCheckResult[];
}

export interface CapabilityVerificationResult {
  ok: boolean;
  protocol: string;
  status: number;
  latencyMs: number;
  contentType: string;
  textOutput: string;
  rawJson: unknown | null;
  audioBase64: string | null;
  audioMime: string | null;
  error: string | null;
}

export interface GatewayYamlPayload {
  path: string;
  exists: boolean;
  content: string;
}

export interface JsonConfigPayload {
  path: string;
  exists: boolean;
  rawText: string;
  value: Record<string, unknown>;
}

export interface AppSettings {
  gateway: GatewaySettings;
  appearance: AppearanceSettings;
  probeEvidence: Record<string, CapabilityProbeRecord[]>;
}

export interface GatewayStatus {
  online: boolean;
  managedByApp: boolean;
  pid: number | null;
  baseUrl: string;
  runningModels: string[];
  configExists: boolean;
  configPath: string;
  engineMode?: string;
}

export interface ResolvedGatewayPaths {
  appDir: string;
  configPath: string;
  listenAddr: string;
  configExists: boolean;
}

export interface AutostartResult {
  enabled: boolean;
  cancelled: boolean;
  message: string;
}

export interface ProbeResult {
  ok: boolean;
  status: number;
  latencyMs: number;
  snippet: string;
  error: string | null;
}

export interface ModelMetaSpec {
  context_window?: number;
  max_output_tokens?: number;
  engine?: string;
  quantization?: string;
  drafter?: string;
  kv_cache?: string;
  vision_residency?: string;
  concurrency?: number;
  custom_quantized?: boolean;
  calibration?: string;
}

export interface ModelEntry {
  id: string;
  name: string;
  description: string;
  contextWindow: number;
  ctxLabel: string;
  engineShort: string;
  customQuantized: boolean;
  efforts: string[];
  meta: ModelMetaSpec;
  engineBinding?: ModelEngineBinding;
  isRunning: boolean;
}

export interface GpuSample {
  name?: string;
  mem_used_mb: number;
  mem_total_mb: number;
  gpu_util_pct: number;
  power_draw_w: number;
  fan_speed_pct?: number;
  temperature_c?: number;
}

export interface HardwareInfo {
  cpu?: {
    model?: string;
    physical_core_count?: number;
    logical_thread_count?: number;
  };
  memory?: {
    capacity_bytes?: number;
  };
  operating_system?: {
    name?: string;
  };
}

export interface MetricsStats {
  total_requests?: number;
  total_input_tokens?: number;
  total_output_tokens?: number;
}

export interface ActivityRow {
  id: string | number;
  model?: string;
  input_tokens?: number;
  output_tokens?: number;
  prompt_tokens_per_second?: number;
  tokens_per_second?: number;
  duration_ms?: number;
  timestamp?: string;
}

export interface ChatMessage {
  role: "user" | "assistant";
  model?: string;
  content: string;
  reasoning?: string;
  streaming?: boolean;
  speed?: string;
  finishReason?: string;
}

export interface ToastItem {
  id: number;
  kind: "info" | "success" | "warn" | "error";
  text: string;
}

/* ============================================================================
 * Model YAML (gateway.yaml `models:` entry) draft model
 * ==========================================================================*/

export interface ModelYamlDraft {
  id: string;
  engine: string;
  name: string;
  description: string;
  capabilities: { context?: number; in?: string[]; out?: string[]; tools?: boolean };
  metadata: ModelMetaSpec & Record<string, unknown>;
  env: Array<{ key: string; value: string }>;
  integrationMode: "cmd" | "proxy";
  cmd: string;
  proxy: string;
  cmdStop: string;
  checkEndpoint: string;
  ttl: number;
  gpuExclusive: boolean;
}
