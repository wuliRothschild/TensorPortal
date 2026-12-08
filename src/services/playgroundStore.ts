import { reactive } from "vue";
import type { ChatMessage, ModelEntry } from "../types";

export type ToastEmitter = (kind: "info" | "success" | "warn" | "error", text: string) => void;

export const playgroundStore = reactive({
  selectedModelId: "",
  effort: "xhigh",
  maxTokensOption: "auto",
  inputPrompt: "",
  messages: [] as ChatMessage[],
  busy: false,
});

let abortCtrl: AbortController | null = null;

export function getModelEfforts(models: ModelEntry[], modelId: string): string[] {
  const m = models.find((x) => x.id === modelId);
  return m?.efforts.length ? m.efforts : ["off", "low", "medium", "xhigh"];
}

export function pickDefaultEffort(efforts: string[], current: string): string {
  if (efforts.includes(current)) return current;
  return efforts[efforts.length - 1] || "xhigh";
}

export function ensurePlaygroundModel(models: ModelEntry[]) {
  if (!models.length) return;
  if (!playgroundStore.selectedModelId || !models.some((m) => m.id === playgroundStore.selectedModelId)) {
    playgroundStore.selectedModelId = models[0].id;
  }
  const efforts = getModelEfforts(models, playgroundStore.selectedModelId);
  playgroundStore.effort = pickDefaultEffort(efforts, playgroundStore.effort);
}

export function setPlaygroundSelection(models: ModelEntry[], modelId: string, preferredEffort?: string) {
  if (modelId && models.some((m) => m.id === modelId)) {
    playgroundStore.selectedModelId = modelId;
  } else {
    ensurePlaygroundModel(models);
  }
  const efforts = getModelEfforts(models, playgroundStore.selectedModelId);
  if (preferredEffort && efforts.includes(preferredEffort)) {
    playgroundStore.effort = preferredEffort;
  } else {
    playgroundStore.effort = pickDefaultEffort(efforts, playgroundStore.effort);
  }
}

export function clearPlaygroundMessages() {
  if (playgroundStore.busy) {
    abortCtrl?.abort();
  }
  playgroundStore.messages = [];
}

export function stopPlaygroundGeneration() {
  abortCtrl?.abort();
}

function resolveMaxTokens(models: ModelEntry[], modelId: string): number {
  if (playgroundStore.maxTokensOption !== "auto") {
    const parsed = Number(playgroundStore.maxTokensOption);
    if (Number.isFinite(parsed) && parsed > 0) return parsed;
  }
  const model = models.find((m) => m.id === modelId);
  const declared = Number(model?.meta?.max_output_tokens || 0);
  if (Number.isFinite(declared) && declared > 0) return declared;
  return 65536;
}

export async function sendPlaygroundPrompt(
  models: ModelEntry[],
  baseUrl: string,
  onToast: ToastEmitter,
  onRefresh: () => void,
  onDelta?: () => void
) {
  const prompt = playgroundStore.inputPrompt.trim();
  const modelId = playgroundStore.selectedModelId;
  if (!prompt || playgroundStore.busy || !modelId) return;

  const efforts = getModelEfforts(models, modelId);
  playgroundStore.inputPrompt = "";

  const historyPayload = playgroundStore.messages
    .filter((m) => m.content.trim().length > 0)
    .map((m) => ({ role: m.role, content: m.content }));
  historyPayload.push({ role: "user", content: prompt });

  playgroundStore.messages.push({ role: "user", content: prompt });
  const reply: ChatMessage = {
    role: "assistant",
    model: modelId,
    reasoning: "",
    content: "",
    streaming: true,
    speed: "",
    finishReason: "",
  };
  playgroundStore.messages.push(reply);
  const reactiveReply = playgroundStore.messages[playgroundStore.messages.length - 1];
  onDelta?.();

  playgroundStore.busy = true;
  abortCtrl = new AbortController();

  const body: Record<string, unknown> = {
    model: modelId,
    messages: historyPayload,
    max_tokens: resolveMaxTokens(models, modelId),
    stream: true,
  };
  if (playgroundStore.effort === "no_think") {
    body.chat_template_kwargs = { reasoning_effort: "no_think" };
  } else if (efforts.includes("no_think")) {
    body.chat_template_kwargs = { reasoning_effort: playgroundStore.effort };
  } else if (playgroundStore.effort === "off") {
    body.chat_template_kwargs = { enable_thinking: false };
  } else if (playgroundStore.effort === "on") {
    body.chat_template_kwargs = { enable_thinking: true };
  } else {
    body.reasoning_effort = playgroundStore.effort;
    body.chat_template_kwargs = { enable_thinking: true };
  }

  const t0 = performance.now();
  let chunks = 0;

  try {
    const cleanBase = baseUrl.replace(/\/+$/, "");
    const res = await fetch(`${cleanBase}/v1/chat/completions`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
      signal: abortCtrl.signal,
    });
    if (!res.ok || !res.body) {
      throw new Error(`HTTP ${res.status}`);
    }

    const reader = res.body.getReader();
    const decoder = new TextDecoder();
    let buf = "";

    while (true) {
      const { value, done } = await reader.read();
      if (done) break;
      buf += decoder.decode(value, { stream: true });
      const lines = buf.split("\n");
      buf = lines.pop() || "";

      for (const raw of lines) {
        const line = raw.trim();
        if (!line.startsWith("data:")) continue;
        const payload = line.slice(5).trim();
        if (payload === "[DONE]") continue;
        try {
          const parsed = JSON.parse(payload);
          const choice = parsed.choices?.[0];
          const d = choice?.delta;
          const reasonDelta = d?.reasoning_content ?? d?.reasoning;
          if (reasonDelta) {
            reactiveReply.reasoning = (reactiveReply.reasoning || "") + reasonDelta;
            chunks++;
          }
          if (d?.content) {
            reactiveReply.content += d.content;
            chunks++;
          }
          if (choice?.finish_reason) {
            reactiveReply.finishReason = String(choice.finish_reason);
          }
        } catch {
          // ignore partial JSON chunk
        }
      }
      onDelta?.();
    }

    const elapsed = Math.max(0.1, (performance.now() - t0) / 1000);
    reactiveReply.speed = `约 ${(chunks / elapsed).toFixed(1)} tok/s · ${elapsed.toFixed(1)}s`;
  } catch (err) {
    if ((err as Error).name !== "AbortError") {
      reactiveReply.content += `\n[请求失败] ${(err as Error).message}`;
      onToast("error", `对话请求失败: ${(err as Error).message}`);
    }
  } finally {
    reactiveReply.streaming = false;
    playgroundStore.busy = false;
    abortCtrl = null;
    onRefresh();
  }
}
