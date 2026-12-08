<script setup lang="ts">
import { computed, ref } from "vue";
import {
  ArrowDown,
  ArrowUp,
  ChevronDown,
  ChevronRight,
  FolderOpen,
  Plus,
  X,
} from "lucide-vue-next";
import { bridge } from "../services/bridge";

const props = withDefaults(
  defineProps<{
    modelValue: unknown;
    label?: string;
    depth?: number;
    pathHint?: boolean;
  }>(),
  { label: "", depth: 0, pathHint: true }
);

const emit = defineEmits<{
  (e: "update:modelValue", value: unknown): void;
  (e: "remove"): void;
}>();

type JsonKind = "null" | "boolean" | "number" | "string" | "array" | "object";

const ADD_TYPES: Array<{ value: JsonKind; label: string }> = [
  { value: "string", label: "字符串" },
  { value: "number", label: "数字" },
  { value: "boolean", label: "布尔" },
  { value: "array", label: "数组" },
  { value: "object", label: "对象" },
  { value: "null", label: "空值" },
];

function kindOf(value: unknown): JsonKind {
  if (value === null || value === undefined) return "null";
  if (Array.isArray(value)) return "array";
  switch (typeof value) {
    case "boolean":
      return "boolean";
    case "number":
      return "number";
    case "string":
      return "string";
    default:
      return "object";
  }
}

const kind = computed<JsonKind>(() => kindOf(props.modelValue));
const isCollection = computed(() => kind.value === "array" || kind.value === "object");
const depth = computed(() => props.depth ?? 0);

const objectEntries = computed<Array<[string, unknown]>>(() => {
  if (kind.value !== "object") return [];
  return Object.entries(props.modelValue as Record<string, unknown>);
});

const arrayItems = computed<unknown[]>(() => {
  if (kind.value !== "array") return [];
  return props.modelValue as unknown[];
});

const collapsed = ref(depth.value >= 3);
const newKey = ref("");
const newType = ref<JsonKind>("string");
const addArrayType = ref<JsonKind>("string");

const indentStyle = computed(() => ({ paddingLeft: `${depth.value * 14}px` }));

function createDefault(type: JsonKind): unknown {
  switch (type) {
    case "string":
      return "";
    case "number":
      return 0;
    case "boolean":
      return false;
    case "array":
      return [];
    case "object":
      return {};
    default:
      return null;
  }
}

function updateSelf(value: unknown) {
  emit("update:modelValue", value);
}

function convertTo(type: JsonKind) {
  if (type === kind.value) return;
  if (type === "object" || type === "array") {
    updateSelf(createDefault(type));
    return;
  }
  const raw = props.modelValue;
  if (type === "null") {
    updateSelf(null);
    return;
  }
  if (type === "boolean") {
    updateSelf(Boolean(raw));
    return;
  }
  if (type === "number") {
    const n = Number(raw);
    updateSelf(Number.isFinite(n) ? n : 0);
    return;
  }
  updateSelf(raw === null || raw === undefined ? "" : String(raw));
}

/* ------------------------------ object ops ------------------------------ */
function setKey(key: string, value: unknown) {
  const next = { ...(props.modelValue as Record<string, unknown>) };
  next[key] = value;
  updateSelf(next);
}

function removeKey(key: string) {
  const next = { ...(props.modelValue as Record<string, unknown>) };
  delete next[key];
  updateSelf(next);
}

function addField() {
  const key = newKey.value.trim();
  if (!key) return;
  setKey(key, createDefault(newType.value));
  newKey.value = "";
}

/* ------------------------------- array ops ------------------------------ */
function setIndex(index: number, value: unknown) {
  const next = [...arrayItems.value];
  next[index] = value;
  updateSelf(next);
}

function removeIndex(index: number) {
  const next = [...arrayItems.value];
  next.splice(index, 1);
  updateSelf(next);
}

function addItem() {
  updateSelf([...arrayItems.value, createDefault(addArrayType.value)]);
}

function moveItem(index: number, delta: number) {
  const next = [...arrayItems.value];
  const target = index + delta;
  if (target < 0 || target >= next.length) return;
  const [item] = next.splice(index, 1);
  next.splice(target, 0, item);
  updateSelf(next);
}

/* ---------------------------- primitive editors ------------------------- */
function onStringInput(ev: Event) {
  updateSelf((ev.target as HTMLInputElement).value);
}

function onNumberInput(ev: Event) {
  const raw = (ev.target as HTMLInputElement).value;
  if (raw.trim() === "") {
    updateSelf(0);
    return;
  }
  const n = Number(raw);
  updateSelf(Number.isFinite(n) ? n : 0);
}

function onBoolToggle(ev: Event) {
  updateSelf((ev.target as HTMLInputElement).checked);
}

const PATHY_KEYS = [
  "exe",
  "cwd",
  "workdir",
  "tokenizer",
  "log",
  "mmproj",
  "model",
  "path",
  "dir",
  "script",
  "config",
  "template",
  "lora",
  "draft",
];

function isPathLike(key: string, value: string): boolean {
  if (!props.pathHint) return false;
  const k = (key || "").toLowerCase();
  if (PATHY_KEYS.some((token) => k.includes(token))) return true;
  if (value.startsWith("--")) return true;
  if (/[\\/]/.test(value)) return true;
  return /\.(gguf|json|exe|dll|safetensors|bin|txt|log|yaml|yml|ps1|bat|cmd|onnx)$/i.test(value);
}

function isDirLike(key: string): boolean {
  const k = (key || "").toLowerCase();
  return k.includes("dir") || k.includes("cwd");
}

const isTauriRuntime =
  typeof window !== "undefined" &&
  Boolean((window as unknown as Record<string, unknown>).__TAURI_INTERNALS__);

async function pickPath(key: string) {
  if (!isTauriRuntime) return;
  try {
    const picked = isDirLike(key)
      ? await bridge.pickDirectory("选择目录")
      : await bridge.pickAnyFile("选择文件");
    if (picked) updateSelf(picked);
  } catch {
    /* picker unavailable */
  }
}
</script>

<template>
  <div class="jvn-node">
    <!-- Collections: collapsible header -->
    <template v-if="isCollection">
      <div class="jvn-row jvn-header" :style="indentStyle">
        <button class="jvn-caret" type="button" @click="collapsed = !collapsed">
          <ChevronRight v-if="collapsed" :size="12" />
          <ChevronDown v-else :size="12" />
        </button>
        <span v-if="label" class="jvn-key">{{ label }}</span>
        <span class="jvn-kind">
          {{ kind === "array" ? `[ ${arrayItems.length} 项 ]` : `{ ${objectEntries.length} 键 }` }}
        </span>
        <span class="jvn-flex" />
        <select
          class="jvn-type-select"
          :value="kind"
          title="转换类型"
          @change="convertTo(($event.target as HTMLSelectElement).value as JsonKind)"
        >
          <option v-for="t in ADD_TYPES" :key="t.value" :value="t.value">{{ t.label }}</option>
        </select>
        <button v-if="depth > 0" class="jvn-icon-btn is-danger" type="button" title="删除该项" @click="emit('remove')">
          <X :size="11" />
        </button>
      </div>

      <div v-if="!collapsed" class="jvn-children">
        <!-- Object entries -->
        <template v-if="kind === 'object'">
          <JsonValueNode
            v-for="[key, value] in objectEntries"
            :key="key"
            :model-value="value"
            :label="key"
            :depth="depth + 1"
            :path-hint="pathHint"
            @update:model-value="setKey(key, $event)"
            @remove="removeKey(key)"
          />

          <div class="jvn-add-row" :style="{ paddingLeft: `${(depth + 1) * 14}px` }">
            <input v-model="newKey" class="input-box jvn-input jvn-add-key" placeholder="新字段名" @keyup.enter="addField" />
            <select v-model="newType" class="jvn-type-select">
              <option v-for="t in ADD_TYPES" :key="t.value" :value="t.value">{{ t.label }}</option>
            </select>
            <button class="jvn-add-btn" type="button" :disabled="!newKey.trim()" @click="addField">
              <Plus :size="11" />
              <span>添加字段</span>
            </button>
          </div>
        </template>

        <!-- Array items -->
        <template v-else>
          <div v-for="(item, idx) in arrayItems" :key="idx" class="jvn-array-item">
            <div class="jvn-item-tools" :style="{ paddingLeft: `${(depth + 1) * 14}px` }">
              <span class="jvn-index">#{{ idx }}</span>
              <button class="jvn-icon-btn" type="button" :disabled="idx === 0" title="上移" @click="moveItem(idx, -1)">
                <ArrowUp :size="11" />
              </button>
              <button
                class="jvn-icon-btn"
                type="button"
                :disabled="idx === arrayItems.length - 1"
                title="下移"
                @click="moveItem(idx, 1)"
              >
                <ArrowDown :size="11" />
              </button>
              <button class="jvn-icon-btn is-danger" type="button" title="删除该项" @click="removeIndex(idx)">
                <X :size="11" />
              </button>
            </div>
            <JsonValueNode
              :model-value="item"
              :label="''"
              :depth="depth + 1"
              :path-hint="pathHint"
              @update:model-value="setIndex(idx, $event)"
              @remove="removeIndex(idx)"
            />
          </div>

          <div class="jvn-add-row" :style="{ paddingLeft: `${(depth + 1) * 14}px` }">
            <select v-model="addArrayType" class="jvn-type-select">
              <option v-for="t in ADD_TYPES" :key="t.value" :value="t.value">{{ t.label }}</option>
            </select>
            <button class="jvn-add-btn" type="button" @click="addItem">
              <Plus :size="11" />
              <span>添加元素</span>
            </button>
          </div>
        </template>
      </div>
    </template>

    <!-- Primitives -->
    <template v-else>
      <div class="jvn-row" :style="indentStyle">
        <span v-if="label" class="jvn-key">{{ label }}</span>
        <span v-else class="jvn-key jvn-key-empty">值</span>

        <template v-if="kind === 'boolean'">
          <label class="tp-switch jvn-switch">
            <input type="checkbox" :checked="Boolean(modelValue)" @change="onBoolToggle" />
            <span class="tp-rocker"></span>
          </label>
          <span class="jvn-bool-text">{{ Boolean(modelValue) ? "true" : "false" }}</span>
        </template>

        <input
          v-if="kind === 'number'"
          class="input-box jvn-input jvn-num"
          type="number"
          :value="Number(modelValue)"
          @input="onNumberInput"
        />

        <template v-else-if="kind === 'string'">
          <input class="input-box jvn-input" type="text" :value="String(modelValue ?? '')" @input="onStringInput" />
          <button
            v-if="isPathLike(label, String(modelValue ?? ''))"
            class="jvn-icon-btn"
            type="button"
            title="浏览选择文件"
            @click="pickPath(label)"
          >
            <FolderOpen :size="11" />
          </button>
        </template>

        <span v-else-if="kind === 'null'" class="jvn-null-badge">null</span>

        <select
          class="jvn-type-select"
          :value="kind"
          title="转换类型"
          @change="convertTo(($event.target as HTMLSelectElement).value as JsonKind)"
        >
          <option v-for="t in ADD_TYPES" :key="t.value" :value="t.value">{{ t.label }}</option>
        </select>

        <button v-if="depth > 0" class="jvn-icon-btn is-danger" type="button" title="删除该项" @click="emit('remove')">
          <X :size="11" />
        </button>
      </div>
    </template>
  </div>
</template>

<style scoped>
.jvn-node {
  display: block;
  min-width: 0;
}

.jvn-row {
  display: flex;
  align-items: center;
  gap: 6px;
  min-height: 24px;
  padding: 1px 0;
  min-width: 0;
}

.jvn-header {
  border-radius: 5px;
}

.jvn-header:hover,
.jvn-row:hover {
  background: rgba(var(--accent-rgb), 0.05);
}

.jvn-caret {
  appearance: none;
  border: none;
  background: transparent;
  color: var(--muted);
  cursor: pointer;
  display: grid;
  place-items: center;
  width: 16px;
  height: 16px;
  flex-shrink: 0;
  padding: 0;
}

.jvn-caret:hover {
  color: var(--accent);
}

.jvn-key {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--accent-2);
  flex-shrink: 0;
  max-width: 42%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.jvn-key-empty {
  color: var(--text-dim);
}

.jvn-kind {
  font-family: var(--font-mono);
  font-size: 10px;
  color: var(--text-dim);
  flex-shrink: 0;
}

.jvn-flex {
  flex: 1;
  min-width: 4px;
}

.jvn-input {
  padding: 3px 7px;
  font-size: 11px;
  font-family: var(--font-mono);
  min-width: 0;
  flex: 1;
  border-radius: 5px;
}

.jvn-num {
  max-width: 130px;
  flex: 0 1 130px;
}

.jvn-type-select {
  appearance: none;
  background: var(--panel-recess);
  color: var(--text-dim);
  border: 1px solid var(--panel-border);
  border-radius: 5px;
  font-family: var(--font-mono);
  font-size: 10px;
  padding: 2px 4px;
  flex-shrink: 0;
  cursor: pointer;
  outline: none;
  max-width: 78px;
}

.jvn-type-select:focus {
  border-color: var(--accent);
}

.jvn-icon-btn {
  appearance: none;
  border: 1px solid var(--panel-border);
  background: var(--panel-recess);
  color: var(--muted);
  border-radius: 5px;
  width: 20px;
  height: 20px;
  display: grid;
  place-items: center;
  cursor: pointer;
  flex-shrink: 0;
  padding: 0;
}

.jvn-icon-btn:hover:not(:disabled) {
  color: var(--accent);
  border-color: var(--accent-border);
}

.jvn-icon-btn:disabled {
  opacity: 0.35;
  cursor: not-allowed;
}

.jvn-icon-btn.is-danger:hover:not(:disabled) {
  color: #fca5a5;
  border-color: rgba(239, 68, 68, 0.45);
}

.jvn-children {
  display: flex;
  flex-direction: column;
  gap: 1px;
  border-left: 1px dashed var(--panel-border);
  margin-left: 8px;
  padding-left: 2px;
}

.jvn-array-item {
  display: flex;
  flex-direction: column;
  gap: 1px;
}

.jvn-item-tools {
  display: flex;
  align-items: center;
  gap: 4px;
  min-height: 18px;
}

.jvn-index {
  font-family: var(--font-mono);
  font-size: 10px;
  color: var(--text-dim);
  min-width: 24px;
}

.jvn-add-row {
  display: flex;
  align-items: center;
  gap: 6px;
  padding-top: 3px;
  padding-bottom: 3px;
}

.jvn-add-key {
  flex: 0 1 150px;
}

.jvn-add-btn {
  appearance: none;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  border: 1px dashed var(--panel-border);
  background: transparent;
  color: var(--muted);
  border-radius: 5px;
  font-size: 10.5px;
  padding: 3px 7px;
  cursor: pointer;
  flex-shrink: 0;
  font-family: var(--font-mono);
}

.jvn-add-btn:hover:not(:disabled) {
  color: var(--accent);
  border-color: var(--accent-border);
  background: var(--accent-soft);
}

.jvn-add-btn:disabled {
  opacity: 0.4;
  cursor: not-allowed;
}

.jvn-null-badge {
  font-family: var(--font-mono);
  font-size: 10px;
  color: var(--text-dim);
  border: 1px dashed var(--panel-border);
  border-radius: 5px;
  padding: 1px 7px;
}

.jvn-switch {
  transform: scale(0.86);
  transform-origin: left center;
}

.jvn-bool-text {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--text);
}
</style>
