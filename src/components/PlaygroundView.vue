<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { Copy, Send, Square, Trash2 } from "lucide-vue-next";
import { effortLabel, isNonThinkingEfforts } from "../services/api";
import {
  clearPlaygroundMessages,
  ensurePlaygroundModel,
  getModelEfforts,
  pickDefaultEffort,
  playgroundStore,
  sendPlaygroundPrompt,
  stopPlaygroundGeneration,
} from "../services/playgroundStore";
import type { ModelEntry } from "../types";

const props = defineProps<{
  models: ModelEntry[];
  baseUrl: string;
}>();

const emit = defineEmits<{
  (e: "toast", kind: "info" | "success" | "warn" | "error", text: string): void;
  (e: "refresh"): void;
}>();

const scrollEl = ref<HTMLElement | null>(null);

const currentEfforts = computed(() =>
  getModelEfforts(props.models, playgroundStore.selectedModelId)
);

watch(
  () => props.models,
  (list) => {
    ensurePlaygroundModel(list);
  },
  { immediate: true }
);

function onModelChanged() {
  playgroundStore.effort = pickDefaultEffort(currentEfforts.value, playgroundStore.effort);
}

async function scrollToBottom() {
  await nextTick();
  if (scrollEl.value) {
    scrollEl.value.scrollTop = scrollEl.value.scrollHeight;
  }
}

watch(
  () => playgroundStore.messages.length,
  () => {
    void scrollToBottom();
  },
  { immediate: true }
);

function copyText(text: string) {
  navigator.clipboard?.writeText(text);
  emit("toast", "success", "已复制输出内容");
}

function sendPrompt() {
  void sendPlaygroundPrompt(
    props.models,
    props.baseUrl,
    (kind, text) => emit("toast", kind, text),
    () => emit("refresh"),
    () => void scrollToBottom()
  );
}
</script>

<template>
  <div class="view-root" style="gap: 12px">
    <!-- 顶部控制栏 -->
    <div class="glass-card row" style="padding: 10px 14px; flex-wrap: wrap; gap: 10px">
      <div class="row" style="gap: 8px">
        <span class="muted" style="font-size: 12.5px">模型</span>
        <select v-model="playgroundStore.selectedModelId" class="select-box" style="width: 220px" @change="onModelChanged">
          <option v-for="m in models" :key="m.id" :value="m.id">{{ m.id }} ({{ m.ctxLabel }})</option>
        </select>
      </div>

      <div class="row" style="gap: 6px; flex-wrap: wrap">
        <span class="muted" style="font-size: 12.5px">思考模式</span>
        <span v-if="isNonThinkingEfforts(currentEfforts)" class="tag">非思考模型（纯直出）</span>
        <template v-else>
          <button
            v-for="eff in currentEfforts"
            :key="eff"
            :class="['chip-btn', { active: playgroundStore.effort === eff }]"
            @click="playgroundStore.effort = eff"
          >
            {{ effortLabel(eff) }}
          </button>
        </template>
      </div>

      <div class="row" style="gap: 6px">
        <span class="muted" style="font-size: 12.5px">最大输出</span>
        <select v-model="playgroundStore.maxTokensOption" class="select-box" style="width: 138px">
          <option value="auto">自动（模型上限）</option>
          <option value="16384">16K</option>
          <option value="32768">32K</option>
          <option value="65536">64K</option>
          <option value="131072">128K</option>
        </select>
      </div>

      <button
        class="btn btn-sm btn-ghost"
        style="margin-left: auto"
        :disabled="!playgroundStore.messages.length"
        @click="clearPlaygroundMessages"
      >
        <Trash2 :size="14" />
        <span>清空会话</span>
      </button>
    </div>

    <!-- 流式消息区 -->
    <div ref="scrollEl" class="glass-card chat-stream">
      <div v-if="!playgroundStore.messages.length" class="empty-chat">
        选择模型后输入问题即可对话。
      </div>

      <div v-for="(msg, idx) in playgroundStore.messages" :key="idx" :class="['msg-card', msg.role]">
        <div class="row-between msg-head">
          <span>{{ msg.role === "user" ? "你" : msg.model }}</span>
          <div class="row" style="gap: 8px">
            <span v-if="msg.finishReason === 'length'" style="color: var(--warn)">
              已达最大输出上限，可调高“最大输出”后重试
            </span>
            <span v-if="msg.speed" class="muted">{{ msg.speed }}</span>
            <button v-if="msg.content" class="copy-mini" title="复制正文" @click="copyText(msg.content)">
              <Copy :size="12" />
            </button>
          </div>
        </div>

        <details v-if="msg.reasoning" class="think-panel" open>
          <summary>思考过程 ({{ msg.reasoning.length }} 字)</summary>
          <pre class="think-body selectable">{{ msg.reasoning }}</pre>
        </details>

        <div class="msg-body selectable">
          {{
            msg.content ||
            (msg.streaming ? (msg.reasoning ? "思考中..." : "生成中...") : msg.finishReason === "length" ? "[输出达到 max_tokens 上限后提前结束]" : "")
          }}
        </div>
      </div>
    </div>

    <!-- 输入区 -->
    <div class="composer-row">
      <textarea
        v-model="playgroundStore.inputPrompt"
        rows="2"
        class="textarea-box composer-input"
        placeholder="输入消息（Ctrl + Enter 发送）..."
        @keydown.ctrl.enter.prevent="sendPrompt"
      ></textarea>
      <button v-if="!playgroundStore.busy" class="btn btn-primary send-btn" @click="sendPrompt">
        <Send :size="15" />
        <span>发送</span>
      </button>
      <button v-else class="btn btn-danger send-btn" @click="stopPlaygroundGeneration">
        <Square :size="14" />
        <span>中断</span>
      </button>
    </div>
  </div>
</template>

<style scoped>
.chat-stream {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 16px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.empty-chat {
  margin: auto;
  color: var(--muted);
  text-align: center;
  max-width: 480px;
  line-height: 1.6;
}

.msg-card {
  padding: 12px 15px;
  border-radius: var(--panel-radius);
  border: 1px solid var(--panel-border);
  background: var(--panel-recess);
  box-shadow: inset 0 1px 4px rgba(0, 0, 0, 0.22);
}

.msg-card.user {
  background: var(--accent-soft);
  border-color: var(--accent-border);
}

.msg-head {
  font-size: 11.5px;
  color: var(--accent);
  font-family: var(--font-mono);
  font-weight: 600;
  margin-bottom: 6px;
}

.copy-mini {
  background: transparent;
  border: none;
  color: var(--muted);
  cursor: pointer;
  padding: 2px;
}

.copy-mini:hover {
  color: var(--text);
}

.think-panel {
  margin-bottom: 8px;
  padding: 8px 10px;
  border-radius: 8px;
  background: rgba(var(--bg-rgb), 0.6);
  border: 1px solid var(--border);
}

.think-panel summary {
  cursor: pointer;
  color: var(--warn);
  font-size: 12px;
  font-weight: 500;
}

.think-body {
  margin: 8px 0 0;
  white-space: pre-wrap;
  word-break: break-word;
  font-family: inherit;
  font-size: 12.5px;
  color: var(--text-soft);
  line-height: 1.55;
}

.msg-body {
  white-space: pre-wrap;
  word-break: break-word;
  line-height: 1.6;
}

.composer-row {
  display: flex;
  gap: 10px;
}

.composer-input {
  flex: 1;
  resize: none;
}

.send-btn {
  min-width: 108px;
}
</style>
