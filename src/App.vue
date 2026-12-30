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
import { THEME_PRESETS } from "./services/themes";
import type {
  ActivityRow,
  AppSettings,
  GatewayStatus,
  GpuSample,
  HardwareInfo,
  MetricsStats,
  ModelEntry,
  ResolvedGatewayPaths,
  TabId,
  ToastItem,
  UnifiedEngineInfo,
} from "./types";

const isTauriRuntime = Boolean(
  typeof window !== "undefined" && (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__
);

const activeTab = ref<TabId>("models");
const settings = ref<AppSettings | null>(null);
const engines = ref<UnifiedEngineInfo[]>([]);
const resolvedPaths = ref<ResolvedGatewayPaths | null>(null);
const gatewayStatus = ref<GatewayStatus | null>(null);
const autostartEnabled = ref(false);
const wallpaperDataUrl = ref("");
const appMemoryMb = ref(0);

const version = ref("-");
const models = ref<ModelEntry[]>([]);
const selectedModelId = ref("");
const pendingCreateEngine = ref<UnifiedEngineInfo | null>(null);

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

async function refreshEngines() {
  if (!isTauriRuntime) return;
  try {
    engines.value = await bridge.listUnifiedEngines();
  } catch {
    // keep current list on transient IPC error
  }
}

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
      if (snap.engines.length) {
        engines.value = snap.engines;
      }
      hardware.value = snap.hardware;
      gpuHistory.value = snap.gpuStats;
      stats.value = snap.stats;
      activity.value = snap.activity;
      if (!selectedModelId.value && snap.models.length) {
        selectedModelId.value = snap.models[0].id;
      }
      ensurePlaygroundModel(snap.models);
    } else {
      await refreshEngines();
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
  if (!isTauriRuntime) return;
  try {
    const saved = await bridge.saveSettings(next);
    settings.value = saved;
    resolvedPaths.value = await bridge.resolveGatewayPaths(saved);
    await applyAppearanceVars(saved);
    await refreshEngines();
    connectLogs();
  } catch (e) {
    pushToast("error", `保存配置失败: ${String(e)}`);
  }
}

async function handleEnginesUpdated(nextList: UnifiedEngineInfo[]) {
  engines.value = nextList;
  await refreshSnapshot();
}

function handleJumpToModel(modelId: string) {
  selectedModelId.value = modelId;
  activeTab.value = "models";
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

onMounted(async () => {
  if (!isTauriRuntime) return;

  const [loaded, liveEngines, auto] = await Promise.all([
    bridge.loadSettings(),
    bridge.listUnifiedEngines().catch(() => [] as UnifiedEngineInfo[]),
    bridge.getAutostartStatus().catch(() => false),
  ]);
  settings.value = loaded;
  engines.value = liveEngines;
  autostartEnabled.value = auto;
  resolvedPaths.value = await bridge.resolveGatewayPaths(loaded);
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
        <div v-if="!isTauriRuntime" class="glass-card" style="padding: 28px; text-align: center; margin: auto">
          <div style="font-weight: 700; font-size: 15px">请在 TensorPortal 桌面端运行</div>
          <div class="muted" style="font-size: 12px; margin-top: 6px">
            本应用直接依赖 Tauri 原生 Rust 网关与本地运行时发现，不提供静态假数据预览。
          </div>
        </div>

        <Transition v-else name="view-fade" mode="out-in">
          <ModelsView
            v-if="activeTab === 'models'"
            key="models"
            v-model:selected-id="selectedModelId"
            :models="models"
            :loading-model="loadingModel"
            :busy="busy"
            :engines="engines"
            :external-create-engine="pendingCreateEngine"
            @load-model="handleLoadModel"
            @unload-model="handleUnloadModel"
            @go-playground="handleGoPlayground"
            @go-engines="activeTab = 'extensions'"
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
            v-else-if="activeTab === 'extensions'"
            key="extensions"
            :engines="engines"
            :models="models"
            :gateway-url="gatewayBaseUrl"
            @engines-updated="handleEnginesUpdated"
            @create-model-for-engine="(eng) => { pendingCreateEngine = eng; activeTab = 'models'; }"
            @open-model="handleJumpToModel"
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
          <span>{{ runningModels.length ? `活跃: ${runningModels.join(", ")}` : `${models.length} 模型就绪 · ${engines.length} 引擎纳管` }}</span>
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
