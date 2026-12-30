<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { Copy, Eraser, RefreshCw, Search } from "lucide-vue-next";

type LogMode = "split" | "upstream" | "proxy" | "http";
type QuickFilter = "all" | "perf" | "errors";

interface ParsedLogLine {
  key: number;
  src: string;
  body: string;
  isProxy: boolean;
  isWarn: boolean;
  isSpeed: boolean;
}

const props = defineProps<{
  upstreamLogs: string;
  proxyLogs: string;
  httpLogs: string;
  connected: boolean;
}>();

const emit = defineEmits<{
  (e: "reconnect"): void;
  (e: "clear"): void;
  (e: "toast", kind: "info" | "success" | "warn" | "error", text: string): void;
}>();

const mode = ref<LogMode>("split");
const quickFilter = ref<QuickFilter>("all");
const keyword = ref("");
const autoScroll = ref(true);

const singleScrollEl = ref<HTMLElement | null>(null);
const upstreamScrollEl = ref<HTMLElement | null>(null);
const proxyScrollEl = ref<HTMLElement | null>(null);

const PERF_RE = /(tok\/s|t\/s|tokens?\/s|prefill|decode|prompt|eval|DONE|kvmem|dflash|draft|accept|speed|ms\/tok)/i;
const ERR_RE = /(error|warn|fail|oom|panic|exception|timeout|refuse|abort)/i;
const TAG_RE = /^(\[[A-Za-z0-9_.:-]+\]|[A-Za-z][A-Za-z0-9._-]{1,24}(?:\s+[A-Za-z0-9_-]+)?:\s+)/;

function filterRawText(raw: string): string[] {
  if (!raw) return [];
  const q = keyword.value.trim().toLowerCase();
  const lines = raw.replace(/\r\n?/g, "\n").split("\n").filter((l) => l.length > 0);
  const filtered =
    !q && quickFilter.value === "all"
      ? lines
      : lines.filter((line) => {
          if (quickFilter.value === "perf" && !PERF_RE.test(line)) return false;
          if (quickFilter.value === "errors" && !ERR_RE.test(line)) return false;
          if (q && !line.toLowerCase().includes(q)) return false;
          return true;
        });
  return filtered.slice(-500);
}

function toParsedLines(lines: string[], isProxy = false): ParsedLogLine[] {
  return lines.map((line, idx) => {
    const m = line.match(TAG_RE);
    const src = m ? m[1].trim() : isProxy ? "[proxy]" : "[engine]";
    const body = m ? line.slice(m[0].length) : line;
    return {
      key: idx,
      src,
      body: body || line,
      isProxy,
      isWarn: ERR_RE.test(line),
      isSpeed: PERF_RE.test(line),
    };
  });
}

const upstreamLines = computed(() => toParsedLines(filterRawText(props.upstreamLogs), false));
const proxyLines = computed(() => toParsedLines(filterRawText(props.proxyLogs), true));
const httpLines = computed(() => toParsedLines(filterRawText(props.httpLogs), true));

const singleLines = computed(() => {
  if (mode.value === "upstream") return upstreamLines.value;
  if (mode.value === "proxy") return proxyLines.value;
  return httpLines.value;
});

async function scrollContainers() {
  if (!autoScroll.value) return;
  await nextTick();
  for (const el of [singleScrollEl.value, upstreamScrollEl.value, proxyScrollEl.value]) {
    if (el) el.scrollTop = el.scrollHeight;
  }
}

watch(
  () => [props.upstreamLogs, props.proxyLogs, props.httpLogs, mode.value, quickFilter.value, keyword.value],
  scrollContainers
);

function copyActiveLogs() {
  const upTxt = filterRawText(props.upstreamLogs).join("\n");
  const pxTxt = filterRawText(props.proxyLogs).join("\n");
  const htTxt = filterRawText(props.httpLogs).join("\n");
  const text =
    mode.value === "split"
      ? `=== 上游引擎日志 ===\n${upTxt}\n\n=== 网关代理日志 ===\n${pxTxt}`
      : mode.value === "upstream"
        ? upTxt
        : mode.value === "proxy"
          ? pxTxt
          : htTxt;
  navigator.clipboard?.writeText(text);
  emit("toast", "success", "已复制当前筛选日志到剪贴板");
}
</script>

<template>
  <div class="view-root" style="gap: 12px">
    <!-- Top Section Toolbar -->
    <div class="section-toolbar">
      <div class="row" style="flex-wrap: wrap; gap: 7px">
        <button :class="['filter-chip', { 'is-active': mode === 'split' }]" @click="mode = 'split'">
          双栏
        </button>
        <button :class="['filter-chip', { 'is-active': mode === 'upstream' }]" @click="mode = 'upstream'">
          引擎日志
        </button>
        <button :class="['filter-chip', { 'is-active': mode === 'proxy' }]" @click="mode = 'proxy'">
          网关日志
        </button>
        <button :class="['filter-chip', { 'is-active': mode === 'http' }]" @click="mode = 'http'">
          HTTP 请求
        </button>
      </div>

      <div class="row" style="flex-wrap: wrap; gap: 8px; margin-left: auto">
        <div style="position: relative; width: 190px">
          <Search :size="13" style="position: absolute; left: 10px; top: 50%; transform: translateY(-50%); color: var(--muted)" />
          <input v-model="keyword" class="input-box" style="padding: 5px 10px 5px 28px; font-size: 12px; border-radius: 99px" placeholder="搜索日志..." />
        </div>

        <button :class="['filter-chip', { 'is-active': quickFilter === 'all' }]" @click="quickFilter = 'all'">全部</button>
        <button :class="['filter-chip', { 'is-active': quickFilter === 'perf' }]" @click="quickFilter = 'perf'">速率 tok/s</button>
        <button :class="['filter-chip', { 'is-active': quickFilter === 'errors' }]" @click="quickFilter = 'errors'">告警/报错</button>

        <span :class="['pill', connected ? 'pill-ok' : 'pill-muted']">
          <i :class="['led-jewel', connected ? 'is-pulse' : 'dot-idle']" style="width: 6px; height: 6px"></i>
          <span>{{ connected ? "已连接" : "连接中" }}</span>
        </span>

        <label class="row muted" style="font-size: 11.5px; cursor: pointer; gap: 7px">
          <span>自动滚底</span>
          <span class="tp-switch">
            <input v-model="autoScroll" type="checkbox" />
            <span class="tp-rocker"></span>
          </span>
        </label>

        <button class="tactile-btn btn-sm" title="重新连接" @click="emit('reconnect')">
          <RefreshCw :size="12" />
        </button>
        <button class="tactile-btn btn-sm" title="清空日志" @click="emit('clear')">
          <Eraser :size="12" />
        </button>
        <button class="tactile-btn btn-sm" @click="copyActiveLogs">
          <Copy :size="12" />
          <span>复制</span>
        </button>
      </div>
    </div>

    <!-- Split Dual-Pane Console -->
    <div v-if="mode === 'split'" class="logs-grid">
      <div class="log-pane">
        <div class="log-pane-head">
          <span>引擎日志</span>
          <span class="concept-tag">upstream</span>
        </div>
        <div ref="upstreamScrollEl" class="log-stream selectable">
          <template v-if="upstreamLines.length">
            <div v-for="l in upstreamLines" :key="l.key" class="log-line">
              <span class="log-src">{{ l.src }}</span>
              <span :class="['log-msg', { 'is-speed': l.isSpeed, 'is-warn': l.isWarn }]">{{ l.body }}</span>
            </div>
          </template>
          <div v-else class="log-empty">
            暂无引擎日志
          </div>
        </div>
      </div>

      <div class="log-pane">
        <div class="log-pane-head">
          <span>网关日志</span>
          <span class="concept-tag" style="color: var(--accent-2); border-color: rgba(56,189,248,0.4)">proxy</span>
        </div>
        <div ref="proxyScrollEl" class="log-stream selectable">
          <template v-if="proxyLines.length">
            <div v-for="l in proxyLines" :key="l.key" class="log-line">
              <span class="log-src is-proxy">{{ l.src }}</span>
              <span :class="['log-msg', { 'is-speed': l.isSpeed, 'is-warn': l.isWarn }]">{{ l.body }}</span>
            </div>
          </template>
          <div v-else class="log-empty">暂无网关日志</div>
        </div>
      </div>
    </div>

    <!-- Single-Stream View -->
    <div v-else class="log-pane" style="flex: 1">
      <div class="log-pane-head">
        <span>
          {{
            mode === "upstream"
              ? "引擎日志"
              : mode === "proxy"
                ? "网关日志"
                : "HTTP 请求日志"
          }}
        </span>
        <span class="concept-tag">{{ mode.toUpperCase() }}</span>
      </div>
      <div ref="singleScrollEl" class="log-stream selectable">
        <template v-if="singleLines.length">
          <div v-for="l in singleLines" :key="l.key" class="log-line">
            <span :class="['log-src', { 'is-proxy': l.isProxy }]">{{ l.src }}</span>
            <span :class="['log-msg', { 'is-speed': l.isSpeed, 'is-warn': l.isWarn }]">{{ l.body }}</span>
          </div>
        </template>
        <div v-else class="log-empty">暂无日志</div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.section-toolbar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  flex-shrink: 0;
}

.logs-grid {
  flex: 1;
  min-height: 0;
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 14px;
}

@media (max-width: 920px) {
  .logs-grid {
    grid-template-columns: 1fr;
  }
}

.log-pane {
  min-height: 0;
  border-radius: var(--panel-radius);
  background: var(--log-bg);
  border: 1px solid var(--panel-border);
  box-shadow: inset 0 2px 10px rgba(0, 0, 0, 0.45);
  overflow: hidden;
  display: flex;
  flex-direction: column;
}

.log-pane-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 10px 14px;
  border-bottom: 1px solid rgba(255, 255, 255, 0.08);
  background: rgba(255, 255, 255, 0.03);
  color: #e2e8f0;
  font-size: 12px;
  font-weight: 600;
}

.log-stream {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 12px 14px;
  font-family: var(--font-mono);
  font-size: 11.5px;
  line-height: 1.6;
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.log-line {
  display: flex;
  gap: 8px;
  word-break: break-word;
}

.log-src {
  color: var(--accent);
  font-weight: 600;
  flex-shrink: 0;
}

.log-src.is-proxy {
  color: var(--accent-2);
}

.log-msg {
  color: var(--log-text);
  white-space: pre-wrap;
}

.log-msg.is-speed {
  color: var(--ok);
}

.log-msg.is-warn {
  color: var(--warn);
}

.log-empty {
  color: #64748b;
  padding: 16px 4px;
}
</style>
