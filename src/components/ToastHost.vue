<script setup lang="ts">
import type { ToastItem } from "../types";

defineProps<{
  toasts: ToastItem[];
}>();
</script>

<template>
  <div class="toast-stack">
    <TransitionGroup name="toast-slide">
      <div v-for="t in toasts" :key="t.id" :class="['toast-item', `toast-${t.kind}`]">
        <span class="toast-dot"></span>
        <span>{{ t.text }}</span>
      </div>
    </TransitionGroup>
  </div>
</template>

<style scoped>
.toast-stack {
  position: fixed;
  right: 18px;
  bottom: 42px;
  z-index: 90;
  display: flex;
  flex-direction: column;
  gap: 8px;
  pointer-events: none;
}

.toast-item {
  pointer-events: auto;
  display: flex;
  align-items: center;
  gap: 8px;
  max-width: 400px;
  padding: 10px 14px;
  border-radius: 10px;
  font-size: 12.5px;
  background: rgba(var(--panel-2-rgb), 0.94);
  backdrop-filter: blur(18px);
  border: 1px solid var(--border-strong);
  color: var(--text);
  box-shadow: 0 10px 28px rgba(0, 0, 0, 0.35);
}

.toast-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  flex-shrink: 0;
  background: var(--accent);
}

.toast-success .toast-dot {
  background: var(--ok);
}

.toast-warn .toast-dot {
  background: var(--warn);
}

.toast-error .toast-dot {
  background: var(--danger);
}

.toast-slide-enter-active,
.toast-slide-leave-active {
  transition: all 220ms var(--ease-spring);
}

.toast-slide-enter-from,
.toast-slide-leave-to {
  opacity: 0;
  transform: translateX(18px) scale(0.96);
}
</style>
