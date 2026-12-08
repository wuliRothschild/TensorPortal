<script setup lang="ts">
import { computed } from "vue";
import {
  Activity,
  Blocks,
  Cpu,
  MessageSquareText,
  Minus,
  Paintbrush,
  PowerOff,
  RefreshCw,
  ScrollText,
  Square,
  X,
} from "lucide-vue-next";
import { bridge } from "../services/bridge";
import type { ActivityRow, GpuSample, ModelEntry, TabId } from "../types";

const props = defineProps<{
  activeTab: TabId;
  online: boolean;
  version: string;
  runningModels: string[];
  models: ModelEntry[];
  gpuStat: GpuSample | null;
  latestActivity: ActivityRow | null;
  busy: boolean;
}>();

const emit = defineEmits<{
  (e: "update:activeTab", tab: TabId): void;
  (e: "refresh"): void;
  (e: "unloadAll"): void;
}>();

const navTabs: Array<{ id: TabId; label: string; icon: unknown }> = [
  { id: "models", label: "模型", icon: Cpu },
  { id: "monitor", label: "硬件", icon: Activity },
  { id: "playground", label: "对话", icon: MessageSquareText },
  { id: "extensions", label: "扩展", icon: Blocks },
  { id: "logs", label: "日志", icon: ScrollText },
  { id: "settings", label: "设置", icon: Paintbrush },
];

const activeSubtitle = computed(() => {
  if (props.runningModels.length) {
    const id = props.runningModels[0];
    const m = props.models.find((x) => x.id === id);
    if (m) {
      return `Active: ${m.id} · ${m.meta.engine || m.engineShort} · ${m.meta.concurrency || 1} 路`;
    }
    return `Active: ${props.runningModels.join(", ")}`;
  }
  return `${props.models.length} 个模型就绪`;
});

const vramText = computed(() => {
  if (!props.gpuStat || !props.gpuStat.mem_total_mb) return "IDLE";
  const usedG = (props.gpuStat.mem_used_mb / 1024).toFixed(1);
  const totG = (props.gpuStat.mem_total_mb / 1024).toFixed(1);
  return `${usedG} / ${totG} GiB`;
});

const decodeText = computed(() => {
  const tps = props.latestActivity?.tokens_per_second;
  if (typeof tps === "number" && tps > 0) return `${tps.toFixed(1)} tok/s`;
  if (props.gpuStat && props.runningModels.length) return `${props.gpuStat.gpu_util_pct}% GPU`;
  return "STANDBY";
});
</script>

<template>
  <header class="tp-titlebar" data-tauri-drag-region>
    <div class="brand" data-tauri-drag-region>
      <div class="brand-mark">
        <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <polygon points="12 2 21 7 21 17 12 22 3 17 3 7 12 2"></polygon>
          <circle cx="12" cy="12" r="3"></circle>
          <line x1="12" y1="2" x2="12" y2="9"></line>
          <line x1="21" y1="17" x2="14.6" y2="13.5"></line>
          <line x1="3" y1="17" x2="9.4" y2="13.5"></line>
        </svg>
      </div>
      <div data-tauri-drag-region style="min-width: 0">
        <div class="brand-name" data-tauri-drag-region>
          <span data-tauri-drag-region>TensorPortal</span>
          <span class="status-capsule">
            <span :class="['led-jewel', props.online ? (props.runningModels.length ? 'is-pulse' : '') : 'dot-err']"></span>
            <span>{{ props.online ? `ONLINE ${props.version}` : "OFFLINE" }}</span>
          </span>
        </div>
        <div class="brand-sub" data-tauri-drag-region :title="activeSubtitle">
          {{ activeSubtitle }}
        </div>
      </div>
    </div>

    <nav class="nav-bar">
      <button
        v-for="tab in navTabs"
        :key="tab.id"
        :class="['nav-item', { active: props.activeTab === tab.id }]"
        @click="emit('update:activeTab', tab.id)"
      >
        <component :is="tab.icon" :size="14" />
        <span>{{ tab.label }}</span>
      </button>
    </nav>

    <div class="title-right">
      <div class="mini-kpi" :title="props.runningModels.length ? props.runningModels.join(', ') : '空闲待命'">
        <span class="mini-kpi-label">VRAM</span>
        <span class="mini-kpi-val">{{ vramText }}</span>
      </div>
      <div class="mini-kpi">
        <span class="mini-kpi-label">DECODE</span>
        <span :class="['mini-kpi-val', { 'is-hot': decodeText !== 'STANDBY' }]">{{ decodeText }}</span>
      </div>

      <button class="btn btn-sm btn-ghost" title="立即刷新" @click="emit('refresh')">
        <RefreshCw :size="14" />
      </button>

      <button
        class="btn btn-sm btn-danger"
        :disabled="props.busy || !props.online || !props.runningModels.length"
        title="卸载全部模型释放显存"
        @click="emit('unloadAll')"
      >
        <PowerOff :size="14" />
        <span>释放显存</span>
      </button>

      <div class="win-btns">
        <button class="win-btn" title="最小化" @click="bridge.minimizeWindow()">
          <Minus :size="15" />
        </button>
        <button class="win-btn" title="最大化 / 还原" @click="bridge.toggleMaximizeWindow()">
          <Square :size="13" />
        </button>
        <button class="win-btn close" title="关闭（最小化至托盘或退出）" @click="bridge.closeWindow()">
          <X :size="15" />
        </button>
      </div>
    </div>
  </header>
</template>
