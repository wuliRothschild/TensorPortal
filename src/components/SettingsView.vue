<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from "vue";
import {
  FileCode2,
  FolderOpen,
  ImagePlus,
  Play,
  PowerOff,
  RefreshCw,
  RotateCcw,
  Save,
  ShieldCheck,
  Sparkles,
  Trash2,
} from "lucide-vue-next";
import { parseDocument } from "yaml";
import { bridge } from "../services/bridge";
import { THEME_PRESETS, applyThemePresetDefaults } from "../services/themes";
import type {
  AppSettings,
  GatewayStatus,
  MotionLevel,
  ResolvedGatewayPaths,
  ThemePreset,
  WindowMaterial,
} from "../types";

const props = defineProps<{
  settings: AppSettings;
  gatewayStatus: GatewayStatus | null;
  resolvedPaths: ResolvedGatewayPaths | null;
  autostartEnabled: boolean;
}>();

const emit = defineEmits<{
  (e: "updateSettings", next: AppSettings): void;
  (e: "toggleAutostart"): void;
  (e: "startGateway"): void;
  (e: "restartGateway"): void;
  (e: "stopGateway"): void;
  (e: "toast", kind: "info" | "success" | "warn" | "error", text: string): void;
}>();

function clone<T>(value: T): T {
  if (value === undefined || value === null) return value;
  return JSON.parse(JSON.stringify(value)) as T;
}

const local = reactive<AppSettings>(clone(props.settings));
const togglingAuto = ref(false);

watch(
  () => props.settings,
  (val) => {
    if (!val) return;
    local.gateway = clone(val.gateway);
    local.appearance = clone(val.appearance);
    local.extensions = val.extensions ? clone(val.extensions) : undefined;
    local.engines = clone(val.engines || []);
  },
  { deep: true }
);

const craftThemes = computed(() => THEME_PRESETS.filter((t) => t.group === "craft"));
const classicThemes = computed(() => THEME_PRESETS.filter((t) => t.group === "classic"));

const materialOptions: Array<{ id: WindowMaterial; label: string; hint: string }> = [
  { id: "solid", label: "纯色底座", hint: "纯净纯色底座与内建光影纹理" },
  { id: "acrylic", label: "Acrylic 液态磨砂", hint: "Windows 11 原生亚克力毛玻璃" },
  { id: "mica", label: "Mica 云母", hint: "轻量桌面色调融合" },
  { id: "tabbed", label: "Tabbed 云母", hint: "高饱和 Mica Alt 桌面融合" },
];

const accentSwatches = [
  "#FF5A1F",
  "#7DD3FC",
  "#E6B35A",
  "#EA580C",
  "#38BDF8",
  "#818CF8",
  "#10B981",
  "#F59E0B",
  "#EC4899",
];

const motionOptions: Array<{ id: MotionLevel; label: string }> = [
  { id: "rich", label: "灵动丰富" },
  { id: "subtle", label: "克制顺滑" },
  { id: "reduced", label: "极简静音" },
];

function commit() {
  emit("updateSettings", clone(local));
}

function pickPreset(theme: ThemePreset) {
  applyThemePresetDefaults(local.appearance, theme);
  commit();
}

async function pickWallpaper() {
  const path = await bridge.pickImageFile();
  if (path) {
    local.appearance.wallpaperPath = path;
    commit();
    emit("toast", "success", "已应用自定义背景壁纸");
  }
}

function clearWallpaper() {
  local.appearance.wallpaperPath = "";
  commit();
  emit("toast", "info", "已清除自定义壁纸");
}

function resetAppearance() {
  local.appearance = {
    theme: "obsidian",
    material: "solid",
    accentColor: "#38BDF8",
    glassOpacity: 0.72,
    blurPx: 20,
    wallpaperPath: "",
    wallpaperOpacity: 0.28,
    wallpaperBlur: 10,
    artBackdrop: false,
    motionLevel: "rich",
    compactDensity: false,
  };
  commit();
  emit("toast", "info", "已还原默认外观样式");
}

async function browseConfig() {
  const p = await bridge.pickExecutableOrFile("选择模型配置文件 gateway.yaml", ["yaml", "yml"]);
  if (p) {
    local.gateway.configPath = p;
    commit();
  }
}

async function onToggleAuto() {
  togglingAuto.value = true;
  try {
    emit("toggleAutostart");
  } finally {
    setTimeout(() => {
      togglingAuto.value = false;
    }, 600);
  }
}

/* ============================================================================
 * 网关全局 YAML 参数（gateway.yaml 顶层 · 纯 GUI 编辑，无需外部编辑器）
 * ==========================================================================*/

interface GatewayGlobalForm {
  healthCheckTimeout: string;
  globalTTL: string;
  unloadTimeout: string;
  startPort: string;
  maxRequestBodyMB: string;
  sendLoadingState: boolean;
  includeAliasesInList: boolean;
}

type NumericGlobalKey =
  | "healthCheckTimeout"
  | "globalTTL"
  | "unloadTimeout"
  | "startPort"
  | "maxRequestBodyMB";

const numericGlobalFields: Array<{
  key: NumericGlobalKey;
  label: string;
  hint: string;
  placeholder: string;
}> = [
  {
    key: "healthCheckTimeout",
    label: "健康检查超时（秒）",
    hint: "healthCheckTimeout",
    placeholder: "30",
  },
  {
    key: "globalTTL",
    label: "全局模型空闲 TTL（秒）",
    hint: "globalTTL",
    placeholder: "300",
  },
  {
    key: "unloadTimeout",
    label: "卸载等待超时（秒）",
    hint: "unloadTimeout",
    placeholder: "20",
  },
  {
    key: "startPort",
    label: "后端起始端口",
    hint: "startPort",
    placeholder: "18204",
  },
  {
    key: "maxRequestBodyMB",
    label: "最大请求体（MB）",
    hint: "maxRequestBodyMB",
    placeholder: "64",
  },
];

const gatewayGlobal = reactive<GatewayGlobalForm>({
  healthCheckTimeout: "",
  globalTTL: "",
  unloadTimeout: "",
  startPort: "",
  maxRequestBodyMB: "",
  sendLoadingState: false,
  includeAliasesInList: false,
});

const yamlRaw = ref("");
const yamlExists = ref(false);
const yamlLoading = ref(false);
const yamlApplying = ref(false);
const yamlError = ref("");
const globalKeyPresence = reactive<Record<string, boolean>>({});

function toInputString(value: unknown): string {
  if (value === null || value === undefined) return "";
  if (typeof value === "boolean") return value ? "true" : "false";
  return String(value);
}

function hasTopLevelKey(flat: Record<string, unknown>, key: string): boolean {
  return Object.prototype.hasOwnProperty.call(flat, key);
}

/** Reads the seven top-level gateway keys out of the YAML AST (comments preserved). */
function hydrateGatewayGlobal(content: string) {
  let flat: Record<string, unknown> = {};
  try {
    const doc = parseDocument(content || "");
    const js = doc.toJS() as unknown;
    if (js && typeof js === "object" && !Array.isArray(js)) {
      flat = js as Record<string, unknown>;
    }
  } catch {
    flat = {};
  }

  for (const field of numericGlobalFields) {
    globalKeyPresence[field.key] = hasTopLevelKey(flat, field.key);
    gatewayGlobal[field.key] = globalKeyPresence[field.key] ? toInputString(flat[field.key]) : "";
  }
  globalKeyPresence.sendLoadingState = hasTopLevelKey(flat, "sendLoadingState");
  globalKeyPresence.includeAliasesInList = hasTopLevelKey(flat, "includeAliasesInList");
  gatewayGlobal.sendLoadingState = flat.sendLoadingState === undefined ? false : Boolean(flat.sendLoadingState);
  gatewayGlobal.includeAliasesInList =
    flat.includeAliasesInList === undefined ? false : Boolean(flat.includeAliasesInList);
}

async function loadGatewayYaml(silent = false) {
  if (yamlLoading.value) return;
  yamlLoading.value = true;
  yamlError.value = "";
  try {
    const payload = await bridge.readGatewayYaml();
    yamlRaw.value = payload.content || "";
    yamlExists.value = Boolean(payload.exists);
    hydrateGatewayGlobal(yamlRaw.value);
    if (!silent) {
      emit(
        "toast",
        "info",
        payload.exists ? "已读取 gateway.yaml 顶层全局参数" : "未找到 gateway.yaml，可直接填写后生成"
      );
    }
  } catch (e) {
    yamlError.value = String(e);
    if (!silent) emit("toast", "error", `读取 gateway.yaml 失败: ${String(e)}`);
  } finally {
    yamlLoading.value = false;
  }
}

/**
 * 只改写这七个顶层节点（其余模型条目、注释、macros、routing 全部原样保留），
 * 然后交给 TensorPortal 原生校验器原子写回并热重载。
 */
async function applyGatewayGlobalParams() {
  if (yamlApplying.value || yamlLoading.value) return;

  let doc: ReturnType<typeof parseDocument>;
  try {
    doc = parseDocument(yamlRaw.value || "models:\n");
  } catch (e) {
    emit("toast", "error", `gateway.yaml 解析失败: ${String(e)}`);
    return;
  }

  for (const field of numericGlobalFields) {
    const raw = (gatewayGlobal[field.key] || "").trim();
    if (!raw) {
      try {
        doc.deleteIn([field.key]);
      } catch {
        /* 该节点本就不存在 */
      }
      continue;
    }
    const num = Number(raw);
    if (!Number.isFinite(num) || num < 0) {
      emit("toast", "warn", `${field.hint} 需要填写不小于 0 的数字`);
      return;
    }
    doc.setIn([field.key], field.key === "startPort" || field.key === "maxRequestBodyMB" ? Math.round(num) : num);
  }
  doc.setIn(["sendLoadingState"], gatewayGlobal.sendLoadingState);
  doc.setIn(["includeAliasesInList"], gatewayGlobal.includeAliasesInList);

  const content = doc.toString({ lineWidth: 0 });
  yamlApplying.value = true;
  yamlError.value = "";
  try {
    const message = await bridge.validateAndWriteGatewayYaml(content);
    yamlRaw.value = content;
    yamlExists.value = true;
    hydrateGatewayGlobal(content);
    emit(
      "toast",
      "success",
      message || "网关全局参数已通过原生校验器原子写回并热重载 gateway.yaml"
    );
  } catch (e) {
    emit("toast", "error", `网关全局参数校验/写入失败: ${String(e)}`);
  } finally {
    yamlApplying.value = false;
  }
}

onMounted(() => {
  void loadGatewayYaml(true);
});
</script>

<template>
  <div class="view-root scroll-y">
    <div class="settings-layout">
      <!-- Left: Appearance -->
      <section class="glass-card sec-box">
        <div class="row-between" style="margin-bottom: 14px">
          <div class="row">
            <Sparkles :size="16" style="color: var(--accent)" />
            <h2 class="sec-title">外观</h2>
          </div>
          <button class="tactile-btn btn-sm" @click="resetAppearance">
            <RotateCcw :size="13" />
            <span>恢复默认</span>
          </button>
        </div>

        <div class="sub-label">拟物主题</div>
        <div class="grid-2" style="margin-bottom: 12px">
          <button
            v-for="t in craftThemes"
            :key="t.id"
            :class="['preset-card', { active: local.appearance.theme === t.id }]"
            @click="pickPreset(t.id)"
          >
            <div class="preset-swatch" :style="{ background: t.swatch }"></div>
            <div style="text-align: left; min-width: 0">
              <div style="font-weight: 700; font-size: 13px">{{ t.name }}</div>
              <div class="muted" style="font-size: 11px; margin-top: 2px">{{ t.desc }}</div>
            </div>
          </button>
        </div>

        <div class="sub-label">经典主题</div>
        <div class="grid-2" style="margin-bottom: 16px">
          <button
            v-for="t in classicThemes"
            :key="t.id"
            :class="['preset-card', { active: local.appearance.theme === t.id }]"
            @click="pickPreset(t.id)"
          >
            <div class="preset-swatch" :style="{ background: t.swatch }"></div>
            <div style="text-align: left; min-width: 0">
              <div style="font-weight: 700; font-size: 13px">{{ t.name }}</div>
              <div class="muted" style="font-size: 11px; margin-top: 2px">{{ t.desc }}</div>
            </div>
          </button>
        </div>

        <div class="sub-label">窗口材质</div>
        <div class="grid-2" style="margin-bottom: 16px">
          <button
            v-for="m in materialOptions"
            :key="m.id"
            :class="['mat-btn', { active: local.appearance.material === m.id }]"
            @click="local.appearance.material = m.id; commit()"
          >
            <div style="font-weight: 600; font-size: 12.5px">{{ m.label }}</div>
            <div class="muted" style="font-size: 11px; margin-top: 2px">{{ m.hint }}</div>
          </button>
        </div>

        <div class="sub-label">强调色与透明度</div>
        <div class="oled-screen" style="margin-bottom: 16px; display: flex; flex-direction: column; gap: 12px">
          <div class="row-between">
            <span class="muted" style="font-size: 12px">主题强调色</span>
            <div class="row" style="gap: 7px; flex-wrap: wrap">
              <button
                v-for="c in accentSwatches"
                :key="c"
                class="color-dot"
                :class="{ active: local.appearance.accentColor.toUpperCase() === c }"
                :style="{ background: c }"
                @click="local.appearance.accentColor = c; commit()"
              ></button>
              <input
                v-model="local.appearance.accentColor"
                type="color"
                title="自定义取色"
                class="color-picker"
                @change="commit"
              />
            </div>
          </div>

          <div class="slider-row">
            <span class="muted">玻璃不透明度 ({{ Math.round(local.appearance.glassOpacity * 100) }}%)</span>
            <input v-model.number="local.appearance.glassOpacity" type="range" min="0.45" max="0.96" step="0.02" @input="commit" />
          </div>

          <div class="slider-row">
            <span class="muted">背景模糊 ({{ local.appearance.blurPx }} px)</span>
            <input v-model.number="local.appearance.blurPx" type="range" min="0" max="36" step="2" @input="commit" />
          </div>
        </div>

        <div class="sub-label">背景与壁纸</div>
        <div class="oled-screen" style="margin-bottom: 16px; display: flex; flex-direction: column; gap: 11px">
          <label class="row-between" style="cursor: pointer">
            <div>
              <div style="font-weight: 600; font-size: 12.5px; font-family: var(--font-sans)">内置艺术背景</div>
              <div class="muted" style="font-size: 11px; margin-top: 2px">使用内置渐变背景</div>
            </div>
            <span class="tp-switch">
              <input v-model="local.appearance.artBackdrop" type="checkbox" @change="commit" />
              <span class="tp-rocker"></span>
            </span>
          </label>

          <div class="row" style="padding-top: 4px; border-top: 1px dashed var(--panel-border)">
            <button class="tactile-btn is-primary btn-sm" @click="pickWallpaper">
              <ImagePlus :size="13" />
              <span>选择本地壁纸图片</span>
            </button>
            <button v-if="local.appearance.wallpaperPath" class="tactile-btn btn-sm" @click="clearWallpaper">
              <Trash2 :size="13" />
              <span>移除</span>
            </button>
            <span class="muted" style="font-size: 11px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap">
              {{ local.appearance.wallpaperPath || "未选择壁纸" }}
            </span>
          </div>

          <template v-if="local.appearance.wallpaperPath">
            <div class="slider-row">
              <span class="muted">壁纸不透明度 ({{ Math.round(local.appearance.wallpaperOpacity * 100) }}%)</span>
              <input v-model.number="local.appearance.wallpaperOpacity" type="range" min="0.05" max="0.85" step="0.03" @input="commit" />
            </div>
            <div class="slider-row">
              <span class="muted">壁纸模糊 ({{ local.appearance.wallpaperBlur }} px)</span>
              <input v-model.number="local.appearance.wallpaperBlur" type="range" min="0" max="28" step="1" @input="commit" />
            </div>
          </template>
        </div>

        <div class="row-between">
          <div>
            <div class="sub-label" style="margin-bottom: 6px">动效与布局</div>
            <div class="row">
              <button
                v-for="mo in motionOptions"
                :key="mo.id"
                :class="['filter-chip', { 'is-active': local.appearance.motionLevel === mo.id }]"
                @click="local.appearance.motionLevel = mo.id; commit()"
              >
                {{ mo.label }}
              </button>
            </div>
          </div>

          <label class="row-between" style="font-size: 12.5px; cursor: pointer; gap: 12px">
            <div>
              <div style="font-weight: 600">紧凑排布</div>
              <div class="muted" style="font-size: 11px; margin-top: 2px">左侧精简列表，右侧宽栏详情</div>
            </div>
            <span class="tp-switch">
              <input v-model="local.appearance.compactDensity" type="checkbox" @change="commit" />
              <span class="tp-rocker"></span>
            </span>
          </label>
        </div>
      </section>

      <!-- Right: System & Gateway -->
      <section class="glass-card sec-box">
        <div class="row" style="margin-bottom: 14px">
          <ShieldCheck :size="16" style="color: var(--ok)" />
          <h2 class="sec-title">系统与网关</h2>
        </div>

        <div class="oled-screen" style="margin-bottom: 14px">
          <div class="row-between">
            <div>
              <div style="font-weight: 600; font-size: 13px; font-family: var(--font-sans)">开机自启</div>
              <div class="muted" style="font-size: 11.5px; margin-top: 3px">
                计划任务 <span class="mono">\TensorPortal\autostart</span>（需管理员授权）
              </div>
            </div>
            <button
              :class="['tactile-btn btn-sm', autostartEnabled ? 'is-primary' : '']"
              :disabled="togglingAuto"
              @click="onToggleAuto"
            >
              {{ autostartEnabled ? "已开启" : "已关闭" }}
            </button>
          </div>
        </div>

        <div class="oled-screen" style="margin-bottom: 14px; display: flex; flex-direction: column; gap: 11px">
          <label class="row-between" style="cursor: pointer">
            <div>
              <div style="font-weight: 600; font-size: 12.5px; font-family: var(--font-sans)">启动时自动开启网关</div>
              <div class="muted" style="font-size: 11px">监听本地 OpenAI / Anthropic 接口</div>
            </div>
            <span class="tp-switch">
              <input v-model="local.gateway.autoStartGateway" type="checkbox" @change="commit" />
              <span class="tp-rocker"></span>
            </span>
          </label>

          <label class="row-between" style="cursor: pointer">
            <div>
              <div style="font-weight: 600; font-size: 12.5px; font-family: var(--font-sans)">关闭窗口最小化至托盘</div>
              <div class="muted" style="font-size: 11px">保留托盘与本地服务运行</div>
            </div>
            <span class="tp-switch">
              <input v-model="local.gateway.closeToTray" type="checkbox" @change="commit" />
              <span class="tp-rocker"></span>
            </span>
          </label>
        </div>

        <div class="sub-label">网关控制 ({{ gatewayStatus?.online ? "运行中" : "已停止" }})</div>
        <div class="row" style="margin-bottom: 16px; flex-wrap: wrap">
          <button class="tactile-btn is-primary btn-sm" :disabled="gatewayStatus?.online" @click="emit('startGateway')">
            <Play :size="13" />
            <span>启动网关</span>
          </button>
          <button class="tactile-btn btn-sm" @click="emit('restartGateway')">
            <RotateCcw :size="13" />
            <span>重启网关</span>
          </button>
          <button class="btn btn-sm btn-danger" :disabled="!gatewayStatus?.online" @click="emit('stopGateway')">
            <PowerOff :size="13" />
            <span>停止网关</span>
          </button>
          <button
            v-if="resolvedPaths?.configPath"
            class="tactile-btn btn-sm"
            @click="bridge.openPathInExplorer(resolvedPaths.configPath)"
          >
            <FolderOpen :size="13" />
            <span>打开配置目录</span>
          </button>
        </div>

        <!-- 网关全局参数 -->
        <div class="sub-label">网关全局参数</div>
        <div class="oled-screen" style="margin-bottom: 16px; display: flex; flex-direction: column; gap: 11px">
          <div class="row-between" style="gap: 10px; flex-wrap: wrap">
            <div class="row" style="gap: 7px; min-width: 0">
              <FileCode2 :size="13" style="color: var(--accent); flex-shrink: 0" />
              <span class="mono muted" style="font-size: 11px">
                {{ yamlExists ? "已加载 gateway.yaml" : "未找到 gateway.yaml" }}
              </span>
            </div>
            <button class="tactile-btn btn-sm" :disabled="yamlLoading || yamlApplying" @click="loadGatewayYaml(false)">
              <RefreshCw :size="13" />
              <span>{{ yamlLoading ? "读取中..." : "重新读取" }}</span>
            </button>
          </div>

          <div class="yaml-param-grid">
            <label v-for="f in numericGlobalFields" :key="f.key" class="yaml-param">
              <span class="yaml-param-label">{{ f.label }}</span>
              <input
                v-model="gatewayGlobal[f.key]"
                class="input-box mono"
                style="font-size: 12px"
                inputmode="numeric"
                :placeholder="globalKeyPresence[f.key] ? f.placeholder : '未设置（留空即移除该键）'"
              />
              <span class="yaml-param-key mono">{{ f.hint }}</span>
            </label>
          </div>

          <div class="yaml-param-switches">
            <label class="row-between" style="cursor: pointer">
              <div>
                <div style="font-weight: 600; font-size: 12.5px; font-family: var(--font-sans)">sendLoadingState</div>
                <div class="muted" style="font-size: 11px; margin-top: 2px">
                  模型冷启动期间向前端回发 loading 状态帧
                  <span class="mono">· {{ globalKeyPresence.sendLoadingState ? "YAML 中已存在" : "YAML 中未设置" }}</span>
                </div>
              </div>
              <span class="tp-switch">
                <input v-model="gatewayGlobal.sendLoadingState" type="checkbox" />
                <span class="tp-rocker"></span>
              </span>
            </label>

            <label class="row-between" style="cursor: pointer">
              <div>
                <div style="font-weight: 600; font-size: 12.5px; font-family: var(--font-sans)">includeAliasesInList</div>
                <div class="muted" style="font-size: 11px; margin-top: 2px">
                  /v1/models 列表同时返回别名条目
                  <span class="mono">· {{ globalKeyPresence.includeAliasesInList ? "YAML 中已存在" : "YAML 中未设置" }}</span>
                </div>
              </div>
              <span class="tp-switch">
                <input v-model="gatewayGlobal.includeAliasesInList" type="checkbox" />
                <span class="tp-rocker"></span>
              </span>
            </label>
          </div>

          <div class="row" style="gap: 9px; flex-wrap: wrap">
            <button
              class="tactile-btn is-primary btn-sm"
              :disabled="yamlApplying || yamlLoading"
              @click="applyGatewayGlobalParams"
            >
              <Save :size="13" />
              <span>{{ yamlApplying ? "校验并写入中..." : "校验并应用网关全局参数" }}</span>
            </button>
            <span v-if="yamlError" class="mono" style="font-size: 10.5px; color: #F87171; word-break: break-all">
              {{ yamlError }}
            </span>
          </div>
        </div>

        <div class="sub-label">原生网关配置与监听端口</div>
        <div style="display: flex; flex-direction: column; gap: 10px">
          <div>
            <div class="muted" style="font-size: 11.5px; margin-bottom: 4px">
              gateway.yaml 路径 {{ resolvedPaths?.configExists ? "✓ 已就绪" : "⚠ 未找到" }}
            </div>
            <div class="row">
              <input v-model="local.gateway.configPath" class="input-box mono" style="font-size: 12px" />
              <button class="tactile-btn btn-sm" style="flex-shrink: 0" @click="browseConfig">浏览</button>
            </div>
          </div>

          <div>
            <div class="muted" style="font-size: 11.5px; margin-bottom: 4px">监听地址与端口</div>
            <div class="row">
              <input v-model="local.gateway.listenAddr" class="input-box mono" style="font-size: 12px" />
              <button class="tactile-btn is-primary btn-sm" style="flex-shrink: 0" @click="commit(); emit('toast', 'success', '网关路径与参数已保存')">
                <Save :size="13" />
                <span>保存配置</span>
              </button>
            </div>
          </div>
        </div>
      </section>
    </div>
  </div>
</template>

<style scoped>
.settings-layout {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 14px;
}

.sec-box {
  padding: 18px;
}

.sec-title {
  margin: 0;
  font-size: 15.5px;
  font-weight: 700;
}

.sub-label {
  font-size: 12px;
  font-weight: 600;
  color: var(--muted);
  margin-bottom: 8px;
}

.preset-card,
.mat-btn {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 10px 11px;
  border-radius: var(--panel-radius);
  border: 1px solid var(--panel-border);
  background: var(--panel-recess);
  color: var(--text);
  cursor: pointer;
  text-align: left;
  box-shadow: inset 0 1px 0 var(--panel-highlight);
  transition: all var(--dur-fast) var(--ease-out);
}

.mat-btn {
  flex-direction: column;
  align-items: flex-start;
  gap: 2px;
}

.preset-card:hover,
.mat-btn:hover {
  border-color: var(--accent-border);
  transform: translateY(-1px);
}

.preset-card.active,
.mat-btn.active {
  border-color: var(--accent);
  background: var(--accent-soft);
  box-shadow: 0 0 0 1px var(--accent-glow), inset 0 1px 0 var(--panel-highlight);
}

.preset-swatch {
  width: 28px;
  height: 28px;
  border-radius: 8px;
  flex-shrink: 0;
  border: 1px solid rgba(255, 255, 255, 0.28);
}

.color-dot {
  width: 20px;
  height: 20px;
  border-radius: 50%;
  border: 2px solid transparent;
  cursor: pointer;
  transition: transform 140ms ease;
}

.color-dot.active {
  border-color: #fff;
  transform: scale(1.15);
}

.color-picker {
  width: 26px;
  height: 22px;
  padding: 0;
  border: 1px solid var(--panel-border);
  border-radius: 5px;
  background: transparent;
  cursor: pointer;
}

.slider-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  font-size: 12px;
}

.slider-row input[type="range"] {
  width: 170px;
  accent-color: var(--accent);
}

/* 网关全局 YAML 参数子卡 */
.yaml-param-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 9px 12px;
}

.yaml-param {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
}

.yaml-param-label {
  font-family: var(--font-sans);
  font-size: 11px;
  font-weight: 600;
  color: var(--muted);
}

.yaml-param-key {
  font-size: 10px;
  color: var(--muted);
  opacity: 0.72;
}

.yaml-param-switches {
  display: flex;
  flex-direction: column;
  gap: 9px;
  padding-top: 9px;
  border-top: 1px dashed var(--panel-border);
}
</style>
