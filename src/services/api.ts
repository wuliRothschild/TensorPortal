import type { ActivityRow, GpuSample, HardwareInfo, MetricsStats, ModelEntry, ModelMetaSpec } from "../types";

export const EFFORT_LABELS: Record<string, string> = {
  off: "关闭思考 (off)",
  no_think: "不思考 (no_think)",
  minimal: "极简 (minimal)",
  low: "低 (low)",
  medium: "中 (medium)",
  high: "高 (high)",
  xhigh: "极高 (xhigh)",
  on: "开启思考 (on)",
};

export function effortLabel(code: string): string {
  return EFFORT_LABELS[code] ?? code;
}

export function fmtInt(n?: number | null): string {
  return typeof n === "number" && Number.isFinite(n) ? n.toLocaleString("zh-CN") : "-";
}

export function visionLabel(raw?: string): string {
  if (!raw) return "-";
  const map: Record<string, string> = {
    cpu: "CPU 原生视觉",
    "gpu-elastic": "弹性 GPU 视觉",
    "elastic-gpu": "弹性 GPU 视觉",
    "gpu-reserved": "GPU 视觉",
  };
  return map[raw] ?? raw;
}

export function parseEfforts(desc: string): string[] {
  const clean = (desc || "").replace("[Self-Quant]", "").trim();
  const parts = clean.split("-");
  const tail = parts.length >= 3 ? parts.slice(2).join("-") : clean;
  return tail
    .split("/")
    .map((s) => s.trim())
    .filter(Boolean);
}

interface RawModelItem {
  id: string;
  name?: string;
  description?: string;
  context_window?: number;
  meta?: {
    tensorportal?: ModelMetaSpec;
    metadata?: ModelMetaSpec;
  };
}

export function mapRawModels(items: RawModelItem[], runningIds: Set<string>): ModelEntry[] {
  return items.map((m) => {
    const ls: ModelMetaSpec = m.meta?.tensorportal ?? m.meta?.metadata ?? {};
    const ctx = m.context_window ?? ls.context_window ?? 0;
    const engineFull = ls.engine || "";
    const engineShort = engineFull.split(" ")[0] || "-";
    return {
      id: m.id,
      name: m.name || m.id,
      description: m.description || "",
      contextWindow: ctx,
      ctxLabel: ctx >= 1000000 ? "1M" : ctx >= 260000 ? "256K" : ctx ? `${Math.round(ctx / 1024)}K` : "-",
      engineShort,
      customQuantized: Boolean(ls.custom_quantized),
      efforts: parseEfforts(m.description || ""),
      meta: ls,
      isRunning: runningIds.has(m.id),
    };
  });
}

async function fetchJson<T>(url: string, timeoutMs = 2500): Promise<T> {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), timeoutMs);
  try {
    const res = await fetch(url, { signal: ctrl.signal });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    return (await res.json()) as T;
  } finally {
    clearTimeout(timer);
  }
}

export interface SnapshotPayload {
  version: string;
  runningIds: Set<string>;
  models: ModelEntry[];
  hardware: HardwareInfo;
  gpuStats: GpuSample[];
  stats: MetricsStats;
  activity: ActivityRow[];
}

export async function fetchGatewaySnapshot(baseUrl: string): Promise<SnapshotPayload> {
  const clean = baseUrl.replace(/\/+$/, "");
  const [runRes, modRes, hwRes, perfRes, statRes, actRes, verRes] = await Promise.all([
    fetchJson<{ running?: Array<{ model: string }> }>(`${clean}/running`),
    fetchJson<{ data?: RawModelItem[] }>(`${clean}/v1/models`),
    fetchJson<HardwareInfo>(`${clean}/api/hardware`).catch(() => ({} as HardwareInfo)),
    fetchJson<{ gpu_stats?: GpuSample[] }>(`${clean}/api/performance`).catch(() => ({ gpu_stats: [] })),
    fetchJson<MetricsStats>(`${clean}/api/metrics/stats`).catch(() => ({} as MetricsStats)),
    fetchJson<{ data?: ActivityRow[] }>(`${clean}/api/metrics/activity`).catch(() => ({ data: [] })),
    fetchJson<{ version?: string }>(`${clean}/api/version`).catch(() => ({ version: "-" })),
  ]);

  const runningSet = new Set((runRes.running || []).map((r) => r.model));
  return {
    version: verRes.version || "-",
    runningIds: runningSet,
    models: mapRawModels(modRes.data || [], runningSet),
    hardware: hwRes,
    gpuStats: perfRes.gpu_stats || [],
    stats: statRes,
    activity: actRes.data || [],
  };
}

export type LogSource = "proxy" | "upstream" | "http";

interface LogEnvelope {
  type?: string;
  data?: string;
}

interface LogChunkPayload {
  source?: LogSource;
  data?: string;
}

export interface LogStreamHandlers {
  onReset: () => void;
  onChunk: (source: LogSource, data: string) => void;
  onStatus: (connected: boolean) => void;
}

export function connectGatewayLogStreams(
  baseUrl: string,
  handlers: LogStreamHandlers
): () => void {
  const clean = baseUrl.replace(/\/+$/, "");
  const query = new URLSearchParams();
  query.append("stream", "proxy");
  query.append("stream", "upstream");
  query.append("stream", "http");
  const url = `${clean}/api/events/logs?${query.toString()}`;

  let es: EventSource | null = null;
  let retryTimer: number | undefined;
  let retryCount = 0;
  let closed = false;

  const connect = () => {
    if (closed) return;
    retryTimer = undefined;
    es = new EventSource(url);

    es.onopen = () => {
      retryCount = 0;
      handlers.onReset();
      handlers.onStatus(true);
    };

    es.onmessage = (ev: MessageEvent) => {
      try {
        const envelope = JSON.parse(String(ev.data)) as LogEnvelope;
        if (envelope.type !== "logData" || !envelope.data) return;
        const payload = JSON.parse(envelope.data) as LogChunkPayload;
        if (payload.source && typeof payload.data === "string") {
          handlers.onChunk(payload.source, payload.data);
        }
      } catch {
        // ignore non-log frames
      }
    };

    es.onerror = () => {
      es?.close();
      es = null;
      handlers.onStatus(false);
      if (closed) return;
      retryCount++;
      const delay = Math.min(1000 * Math.pow(2, retryCount - 1), 5000);
      retryTimer = window.setTimeout(connect, delay);
    };
  };

  connect();

  return () => {
    closed = true;
    if (retryTimer !== undefined) window.clearTimeout(retryTimer);
    es?.close();
    es = null;
    handlers.onStatus(false);
  };
}

export async function loadGatewayModel(baseUrl: string, id: string): Promise<void> {
  const clean = baseUrl.replace(/\/+$/, "");
  const res = await fetch(`${clean}/upstream/${encodeURIComponent(id)}/?_=${Date.now()}`);
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
}

export async function unloadGatewayModel(baseUrl: string, id: string): Promise<void> {
  const clean = baseUrl.replace(/\/+$/, "");
  const res = await fetch(`${clean}/api/models/unload/${encodeURIComponent(id)}`, { method: "POST" });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
}

export async function unloadAllGatewayModels(baseUrl: string): Promise<void> {
  const clean = baseUrl.replace(/\/+$/, "");
  const res = await fetch(`${clean}/api/models/unload`, { method: "POST" });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
}
