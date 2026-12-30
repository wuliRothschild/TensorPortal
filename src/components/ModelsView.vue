<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { AlertTriangle, Copy, CopyPlus, ExternalLink, MessageSquareText, Play, Plus, PowerOff, Search, SlidersHorizontal } from "lucide-vue-next";
import { bindingStatusLabel, effortLabel, fmtInt, isNonThinkingEfforts, visionLabel } from "../services/api";
import { bridge } from "../services/bridge";
import type { ModelEntry, UnifiedEngineInfo } from "../types";
import ModelEditorModal from "./ModelEditorModal.vue";

type ToastKind = "info" | "success" | "warn" | "error";

const props = defineProps<{
  models: ModelEntry[];
  selectedId: string;
  loadingModel: string;
  busy: boolean;
  engines?: UnifiedEngineInfo[];
  externalCreateEngine?: UnifiedEngineInfo | null;
}>();

const emit = defineEmits<{
  (e: "update:selectedId", id: string): void;
  (e: "loadModel", id: string): void;
  (e: "unloadModel", id: string): void;
  (e: "goPlayground", id: string, effort?: string): void;
  (e: "goEngines"): void;
  (e: "modelsChanged"): void;
  (e: "consumeExternalCreate"): void;
  (e: "toast", kind: ToastKind, text: string): void;
}>();

const query = ref("");
const engineFilter = ref("all");
const activeEffortById = ref<Record<string, string>>({});

/* ------------------------------ derived lists ---------------------------- */
const availableEngines = computed(() =>
  Array.from(new Set(props.models.map((m) => m.engineShort).filter((x) => x && x !== "-")))
);

const engineCounts = computed(() => {
  const acc: Record<string, number> = {};
  for (const m of props.models) {
    if (!m.engineShort || m.engineShort === "-") continue;
    acc[m.engineShort] = (acc[m.engineShort] || 0) + 1;
  }
  return acc;
});

const selfQuantCount = computed(() => props.models.filter((m) => m.customQuantized).length);

const filteredModels = computed(() => {
  const q = query.value.trim().toLowerCase();
  return props.models.filter((m) => {
    if (engineFilter.value === "self" && !m.customQuantized) return false;
    if (
      engineFilter.value !== "all" &&
      engineFilter.value !== "self" &&
      (m.engineShort || "") !== engineFilter.value
    ) {
      return false;
    }
    if (!q) return true;
    return `${m.id} ${m.name} ${m.description} ${m.meta.quantization || ""}`.toLowerCase().includes(q);
  });
});

const selectedModel = computed(
  () => props.models.find((m) => m.id === props.selectedId) || filteredModels.value[0] || props.models[0] || null
);

watch(
  selectedModel,
  (m) => {
    if (!m) return;
    if (!activeEffortById.value[m.id] && m.efforts.length) {
      activeEffortById.value[m.id] = m.efforts.includes("medium")
        ? "medium"
        : m.efforts[m.efforts.length - 1];
    }
  },
  { immediate: true }
);

const currentEffort = computed(() => {
  const m = selectedModel.value;
  if (!m) return "";
  return activeEffortById.value[m.id] || m.efforts[0] || "";
});

function pickEffort(ef: string) {
  if (!selectedModel.value) return;
  activeEffortById.value[selectedModel.value.id] = ef;
}

function isGpuPlacement(vision?: string): boolean {
  const v = (vision || "").toLowerCase();
  return v.includes("gpu");
}

function openHf(repo: string) {
  bridge.openExternalUrl(`https://huggingface.co/${repo}`);
}

function copyAlias(text: string) {
  navigator.clipboard?.writeText(text);
}

/* --------------------------- pure-GUI CRUD state -------------------------- */
const editorOpen = ref(false);
const editorMode = ref<"create" | "edit" | "clone">("create");
const editorModelId = ref("");
const editorPresetEngine = ref<UnifiedEngineInfo | null>(null);

function isBindingBroken(m: ModelEntry): boolean {
  return Boolean(m.engineBinding && m.engineBinding.status !== "ready");
}

function liveEngineBadge(m: ModelEntry): string {
  const b = m.engineBinding;
  if (b && b.engineFamily) {
    return b.engineVersion ? `${b.engineFamily} ${b.engineVersion}` : b.engineFamily;
  }
  return m.meta.engine || m.engineShort;
}

function openEditor(mode: "create" | "edit" | "clone", modelId = "", engine: UnifiedEngineInfo | null = null) {
  editorMode.value = mode;
  editorModelId.value = modelId;
  editorPresetEngine.value = engine;
  editorOpen.value = true;
}

function openCreate() {
  openEditor("create");
}

function openEdit() {
  if (!selectedModel.value) return;
  openEditor("edit", selectedModel.value.id);
}

function openClone() {
  if (!selectedModel.value) return;
  openEditor("clone", selectedModel.value.id);
}

function onModalSaved() {
  emit("modelsChanged");
}

/* ---------------------- external create-trigger handoff ------------------- */
watch(
  () => props.externalCreateEngine,
  (eng) => {
    if (!eng) return;
    openEditor("create", "", eng);
    emit("consumeExternalCreate");
  }
);
</script>

<template>
  <div class="view-root tp-models-view">
    <!-- Top Section Toolbar -->
    <div class="section-toolbar">
      <div class="filter-group">
        <button :class="['filter-chip', { 'is-active': engineFilter === 'all' }]" @click="engineFilter = 'all'">
          全部 ({{ models.length }})
        </button>
        <button :class="['filter-chip', { 'is-active': engineFilter === 'self' }]" @click="engineFilter = 'self'">
          自量化 ({{ selfQuantCount }})
        </button>
        <button
          v-for="eng in availableEngines"
          :key="eng"
          :class="['filter-chip', { 'is-active': engineFilter === eng }]"
          @click="engineFilter = eng"
        >
          {{ eng }} ({{ engineCounts[eng] }})
        </button>
      </div>

      <div class="toolbar-actions">
        <div class="search-wrap">
          <Search :size="13" class="search-ico" />
          <input v-model="query" class="input-box search-input" placeholder="搜索模型..." />
        </div>
        <button class="tactile-btn btn-sm add-btn" type="button" title="添加模型" @click="openCreate">
          <Plus :size="13" />
          <span>添加模型</span>
        </button>
      </div>
    </div>

    <!-- Main Model Cards & Inspector Deck -->
    <div class="models-layout">
      <div class="model-grid-scroll">
        <div class="model-grid">
          <article
            v-for="m in filteredModels"
            :key="m.id"
            :class="['model-card', { 'is-selected': selectedModel?.id === m.id }]"
            @click="emit('update:selectedId', m.id)"
          >
            <div class="card-top">
              <div style="flex: 1; min-width: 0; overflow: hidden">
                <div class="card-name">
                  <span v-if="m.isRunning" class="led-jewel is-pulse" title="当前已加载入显存"></span>
                  <span class="selectable">{{ m.id }}</span>
                </div>
                <div class="card-repo" :title="m.name">{{ m.name }}</div>
              </div>
              <span :class="['tag', m.customQuantized ? 'is-selfquant' : '']" style="flex-shrink: 0">
                {{ m.customQuantized ? "Self-Quant" : "Upstream" }}
              </span>
            </div>

            <div class="badge-row">
              <span class="tag">{{ liveEngineBadge(m) }}</span>
              <span v-if="isBindingBroken(m)" class="tag" style="color: var(--danger); border-color: rgba(239, 68, 68, 0.45); background: var(--danger-soft)" :title="m.engineBinding?.error || ''">
                {{ bindingStatusLabel(m.engineBinding?.status) }}
              </span>
              <span :class="['tag', isGpuPlacement(m.meta.vision_residency) ? 'is-gpu' : 'is-cpu']">
                {{ m.meta.vision_residency || "-" }}
              </span>
              <span class="tag">{{ m.meta.concurrency || 1 }} 路</span>
            </div>

            <div class="card-specs">
              <div>
                <span class="spec-label">量化结构</span>
                <span class="spec-val" :title="m.meta.quantization || '-'">{{ m.meta.quantization || "-" }}</span>
              </div>
              <div>
                <span class="spec-label">投机草稿</span>
                <span class="spec-val" :title="m.meta.drafter || '-'">{{ m.meta.drafter || "-" }}</span>
              </div>
              <div>
                <span class="spec-label">窗口 / 状态</span>
                <span class="spec-val" :style="{ color: m.isRunning ? 'var(--accent)' : 'var(--muted)' }">
                  {{ m.ctxLabel }} · {{ m.isRunning ? "Active" : "Standby" }}
                </span>
              </div>
            </div>
          </article>
        </div>

        <div v-if="!filteredModels.length" class="muted" style="padding: 40px 12px; text-align: center">
          当前筛选条件下无匹配模型
        </div>
      </div>

      <!-- Right Inspector Deck -->
      <aside class="inspector-panel glass-card">
        <div v-if="selectedModel" :key="selectedModel.id" class="inspector-inner">
            <div class="inspector-header">
              <div style="min-width: 0">
                <div class="inspector-eyebrow">模型详情</div>
                <div class="inspector-title selectable">{{ selectedModel.id }}</div>
              </div>
              <div class="header-side">
                <span :class="['tag', selectedModel.isRunning ? 'is-gpu' : '']">
                  {{ selectedModel.isRunning ? `ACTIVE · ${selectedModel.meta.concurrency || 1} 路` : `STANDBY · ${selectedModel.meta.concurrency || 1} 路` }}
                </span>
                <button
                  class="icon-copy-btn"
                  type="button"
                  :title="`克隆 ${selectedModel.id} 为新模型`"
                  @click="openClone"
                >
                  <CopyPlus :size="13" />
                </button>
              </div>
            </div>

            <div class="oled-screen selectable">
              <div class="oled-row">
                <span class="oled-k">HF Repo   :</span>
                <a href="#" class="oled-link" @click.prevent="openHf(selectedModel.name)">
                  {{ selectedModel.name }}
                  <ExternalLink :size="11" style="vertical-align: -1px; margin-left: 3px" />
                </a>
              </div>
              <div class="oled-row">
                <span class="oled-k">Engine    :</span>
                <span>{{ liveEngineBadge(selectedModel) }} ({{ selectedModel.engineBinding?.engineId || "未绑定" }})</span>
              </div>
              <div class="oled-row">
                <span class="oled-k">Context   :</span>
                <span>{{ fmtInt(selectedModel.contextWindow) }} / max {{ fmtInt(selectedModel.meta.max_output_tokens) }}</span>
              </div>
              <div class="oled-row">
                <span class="oled-k">Quant     :</span>
                <span>{{ selectedModel.meta.quantization || "-" }}</span>
              </div>
              <div class="oled-row">
                <span class="oled-k">KV Cache  :</span>
                <span>{{ selectedModel.meta.kv_cache || "-" }}</span>
              </div>
              <div class="oled-row">
                <span class="oled-k">Drafter   :</span>
                <span>{{ selectedModel.meta.drafter || "-" }}</span>
              </div>
              <div class="oled-row">
                <span class="oled-k">Vision    :</span>
                <span>{{ visionLabel(selectedModel.meta.vision_residency) }}</span>
              </div>
            </div>

            <div class="effort-row">
              <div class="effort-label">
                <span>思考模式</span>
                <span class="mono" style="color: var(--accent)">
                  {{ isNonThinkingEfforts(selectedModel.efforts) ? "非思考模型（纯直出）" : effortLabel(currentEffort) }}
                </span>
              </div>
              <div v-if="!isNonThinkingEfforts(selectedModel.efforts)" class="effort-pills">
                <button
                  v-for="ef in selectedModel.efforts"
                  :key="ef"
                  :class="['effort-btn', { 'is-active': currentEffort === ef }]"
                  @click="pickEffort(ef)"
                >
                  {{ ef }}
                </button>
              </div>
            </div>

            <div class="oled-screen alias-bar">
              <span class="muted" style="flex-shrink: 0">网关描述:</span>
              <span class="selectable" style="color: var(--accent-2); overflow: hidden; text-overflow: ellipsis; white-space: nowrap">
                {{ selectedModel.description }}
              </span>
              <button class="icon-copy-btn" title="复制模型 ID" @click="copyAlias(selectedModel.id)">
                <Copy :size="12" />
              </button>
            </div>

            <div
              v-if="isBindingBroken(selectedModel)"
              class="oled-screen"
              style="color: var(--danger); border-color: rgba(239, 68, 68, 0.45); display: flex; flex-direction: column; gap: 6px"
            >
              <div class="row" style="gap: 6px; font-weight: 600">
                <AlertTriangle :size="13" />
                <span>{{ bindingStatusLabel(selectedModel.engineBinding?.status) }} · 网关门禁已阻止启动</span>
              </div>
              <div style="font-size: 11px; opacity: 0.92">{{ selectedModel.engineBinding?.error }}</div>
              <div>
                <button class="tactile-btn btn-sm" type="button" @click="emit('goEngines')">前往后端引擎中心处理</button>
              </div>
            </div>

            <div class="action-grid">
              <button
                class="tactile-btn is-primary"
                :disabled="loadingModel === selectedModel.id || selectedModel.isRunning || isBindingBroken(selectedModel)"
                @click="emit('loadModel', selectedModel.id)"
              >
                <Play :size="14" />
                <span>{{ loadingModel === selectedModel.id ? "加载中..." : "加载模型" }}</span>
              </button>

              <button
                class="tactile-btn"
                :disabled="!selectedModel.isRunning || busy"
                @click="emit('unloadModel', selectedModel.id)"
              >
                <PowerOff :size="14" />
                <span>卸载模型</span>
              </button>

              <button
                class="tactile-btn"
                @click="emit('goPlayground', selectedModel.id, currentEffort)"
              >
                <MessageSquareText :size="14" />
                <span>对话</span>
              </button>

              <button class="tactile-btn" type="button" @click="openEdit">
                <SlidersHorizontal :size="14" />
                <span>配置模型</span>
              </button>
            </div>
          </div>

          <div v-else class="muted" style="padding: 40px 16px; text-align: center">
            等待网关同步模型清单（http://127.0.0.1:8848）
          </div>
      </aside>
    </div>

    <!-- Pure GUI Model Configurator -->
    <ModelEditorModal
      :open="editorOpen"
      :mode="editorMode"
      :initial-model-id="editorModelId"
      :preset-engine="editorPresetEngine"
      :engines="props.engines || []"
      @close="editorOpen = false"
      @saved="onModalSaved"
      @toast="(k, t) => emit('toast', k, t)"
    />
  </div>
</template>

<style scoped>
.section-toolbar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 10px;
  flex-shrink: 0;
}

.filter-group {
  display: flex;
  flex-wrap: wrap;
  gap: 7px;
}

.toolbar-actions {
  display: flex;
  align-items: center;
  gap: 8px;
}

.search-wrap {
  position: relative;
  width: 220px;
}

.search-ico {
  position: absolute;
  left: 10px;
  top: 50%;
  transform: translateY(-50%);
  color: var(--muted);
  pointer-events: none;
}

.search-input {
  padding: 5px 10px 5px 29px;
  font-size: 12px;
  border-radius: 999px;
}

.add-btn {
  border-radius: 999px;
  color: var(--accent);
  border-color: var(--accent-border);
}

.add-btn:hover:not(:disabled) {
  background: var(--accent-soft);
}

.models-layout {
  flex: 1;
  min-height: 0;
  display: grid;
  grid-template-columns: minmax(0, 1.58fr) minmax(320px, 0.92fr);
  gap: 14px;
  align-items: stretch;
}

/* top breathing padding: keeps row-1 card hover lift clear of the toolbar */
.model-grid-scroll {
  min-height: 0;
  overflow-y: auto;
  padding: 8px 6px 10px 2px;
}

.model-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 11px;
  padding-bottom: 4px;
}

.model-card {
  position: relative;
  padding: 13px 14px;
  border-radius: var(--panel-radius);
  background: var(--panel-bg);
  border: 1px solid var(--panel-border);
  box-shadow: 0 4px 14px rgba(0, 0, 0, 0.14), inset 0 1px 0 var(--panel-highlight);
  cursor: pointer;
  transition: all 0.22s var(--ease-out);
  display: flex;
  flex-direction: column;
  gap: 8px;
}

:root[data-theme="ceramic-arch"] .model-card,
:root[data-theme="daylight"] .model-card {
  box-shadow: 0 2px 8px rgba(24, 20, 14, 0.05), inset 0 1px 0 #ffffff;
}

.model-card:hover {
  transform: translateY(-2px);
  border-color: var(--accent-border);
}

.model-card.is-selected {
  border-color: var(--accent);
  box-shadow: 0 0 0 1px var(--accent-glow), 0 10px 22px rgba(0, 0, 0, 0.22), inset 0 1px 0 var(--panel-highlight);
}

:root[data-theme="swiss-optical"] .model-card.is-selected::after {
  content: "";
  position: absolute;
  top: 0;
  left: 0;
  width: 3px;
  height: 100%;
  background: var(--accent);
  border-radius: 4px 0 0 4px;
}

:root[data-theme="liquid-mercury"] .model-card.is-selected {
  background: linear-gradient(155deg, rgba(125, 211, 252, 0.19) 0%, rgba(255, 255, 255, 0.06) 100%);
}

.card-top {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 8px;
}

.card-name {
  font-size: 14.5px;
  font-weight: 700;
  letter-spacing: -0.01em;
  display: flex;
  align-items: center;
  gap: 7px;
}

.card-repo {
  font-family: var(--font-mono);
  font-size: 10.5px;
  color: var(--text-dim);
  margin-top: 2px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.badge-row {
  display: flex;
  flex-wrap: wrap;
  gap: 5px;
  align-items: center;
}

.card-specs {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 6px;
  padding-top: 8px;
  border-top: 1px dashed var(--panel-border);
  font-size: 11px;
}

.spec-label {
  color: var(--text-dim);
  font-size: 10px;
  display: block;
}

.spec-val {
  font-family: var(--font-mono);
  color: var(--text);
  font-size: 11px;
  font-weight: 600;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  display: block;
  margin-top: 1px;
}

/* Right Inspector Deck */
.inspector-panel {
  min-height: 0;
  overflow-y: auto;
  padding: 16px 18px;
}

.inspector-inner {
  display: flex;
  flex-direction: column;
  gap: 13px;
}

.inspector-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding-bottom: 11px;
  border-bottom: 1px solid var(--panel-border);
}

.header-side {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
}

.inspector-eyebrow {
  font-family: var(--font-mono);
  font-size: 10px;
  letter-spacing: 0.08em;
  text-transform: uppercase;
  color: var(--accent);
}

.inspector-title {
  font-size: 17px;
  font-weight: 700;
  margin-top: 2px;
}

.oled-row {
  display: flex;
  gap: 6px;
  align-items: baseline;
}

.oled-k {
  color: var(--text-dim);
  flex-shrink: 0;
  white-space: pre;
}

.oled-link {
  color: var(--accent-2);
  text-decoration: none;
  word-break: break-all;
}

.oled-link:hover {
  text-decoration: underline;
}

.effort-row {
  display: flex;
  flex-direction: column;
  gap: 7px;
}

.effort-label {
  font-size: 11.5px;
  color: var(--muted);
  font-weight: 600;
  display: flex;
  justify-content: space-between;
  gap: 8px;
}

.effort-pills {
  display: flex;
  flex-wrap: wrap;
  gap: 5px;
}

.effort-btn {
  appearance: none;
  border: 1px solid var(--panel-border);
  background: var(--panel-recess);
  color: var(--muted);
  padding: 5px 10px;
  border-radius: 6px;
  font-family: var(--font-mono);
  font-size: 11px;
  cursor: pointer;
  transition: all 0.18s ease;
}

.effort-btn:hover {
  color: var(--text);
  border-color: var(--accent-border);
}

.effort-btn.is-active {
  background: var(--accent);
  border-color: var(--accent);
  color: var(--btn-primary-fg);
  font-weight: 700;
  box-shadow: 0 2px 10px var(--accent-glow);
}

.alias-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.icon-copy-btn {
  appearance: none;
  border: 1px solid var(--panel-border);
  background: var(--panel-bg);
  color: var(--muted);
  padding: 4px 6px;
  border-radius: 5px;
  cursor: pointer;
  display: grid;
  place-items: center;
  flex-shrink: 0;
}

.icon-copy-btn:hover {
  color: var(--accent);
  border-color: var(--accent-border);
}

.action-grid {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 9px;
}

@media (max-width: 960px) {
  .models-layout {
    grid-template-columns: 1fr;
  }
}
</style>

<style>
/* Compact Density Layout: narrow model-selector rail on left + wide inspector deck on right */
:root[data-density="compact"] .tp-models-view .models-layout {
  grid-template-columns: minmax(268px, 316px) minmax(0, 1fr);
  gap: 12px;
}

:root[data-density="compact"] .tp-models-view .model-grid-scroll {
  padding: 6px 6px 10px 2px;
}

:root[data-density="compact"] .tp-models-view .model-grid {
  grid-template-columns: minmax(0, 1fr);
  gap: 7px;
}

:root[data-density="compact"] .tp-models-view .model-card {
  padding: 9px 12px;
  gap: 5px;
}

:root[data-density="compact"] .tp-models-view .card-name {
  font-size: 13.5px;
}

:root[data-density="compact"] .tp-models-view .card-repo {
  font-size: 10px;
}

:root[data-density="compact"] .tp-models-view .card-specs {
  display: none;
}

:root[data-density="compact"] .tp-models-view .search-wrap {
  width: 260px;
}

:root[data-density="compact"] .tp-models-view .inspector-panel {
  padding: 20px 24px;
}

:root[data-density="compact"] .tp-models-view .inspector-inner {
  gap: 15px;
}

:root[data-density="compact"] .tp-models-view .inspector-title {
  font-size: 20px;
}

:root[data-density="compact"] .tp-models-view .inspector-panel .oled-screen:not(.alias-bar) {
  padding: 14px 16px;
  font-size: 12.5px;
  line-height: 1.85;
}

:root[data-density="compact"] .tp-models-view .action-grid {
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: 10px;
}

@media (max-width: 1180px) {
  :root[data-density="compact"] .tp-models-view .action-grid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}

@media (max-width: 960px) {
  :root[data-density="compact"] .tp-models-view .models-layout {
    grid-template-columns: 1fr;
  }
}
</style>
