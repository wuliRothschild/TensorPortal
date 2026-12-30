<script setup lang="ts">
import { computed } from "vue";
import { fmtInt } from "../services/api";
import type { ActivityRow, GpuSample, HardwareInfo, MetricsStats } from "../types";

const props = defineProps<{
  gpuHistory: GpuSample[];
  hardware: HardwareInfo;
  stats: MetricsStats;
  activity: ActivityRow[];
  runningModels: string[];
}>();

const latest = computed(() =>
  props.gpuHistory.length ? props.gpuHistory[props.gpuHistory.length - 1] : null
);

const latestAct = computed(() => (props.activity.length ? props.activity[0] : null));

const vramPct = computed(() => {
  if (!latest.value || !latest.value.mem_total_mb) return "0.0";
  return ((latest.value.mem_used_mb * 100) / latest.value.mem_total_mb).toFixed(1);
});

const litVramSegments = computed(() => {
  if (!latest.value || !latest.value.mem_total_mb) return 0;
  return Math.max(0, Math.min(24, Math.round((latest.value.mem_used_mb / latest.value.mem_total_mb) * 24)));
});

const vuNeedleTransform = computed(() => {
  const pct = Math.max(0, Math.min(100, latest.value?.gpu_util_pct ?? 0));
  const deg = -56 + (pct / 100) * 112;
  return `rotate(${deg.toFixed(1)}deg)`;
});

const ramGiB = computed(() => {
  const b = props.hardware.memory?.capacity_bytes;
  return b ? (b / 1024 ** 3).toFixed(0) : "-";
});

const samples = computed(() => props.gpuHistory.slice(-48));

const vramPath = computed(() => {
  const arr = samples.value;
  if (arr.length < 2) return "";
  const w = 600;
  const h = 122;
  return arr
    .map((p, i) => {
      const x = (i / (arr.length - 1)) * w;
      const ratio = Math.min(1, p.mem_used_mb / Math.max(1, p.mem_total_mb));
      const y = h - Math.max(4, Math.min(h - 8, ratio * (h - 14)));
      return `${i === 0 ? "M" : "L"}${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join(" ");
});

const vramArea = computed(() => {
  if (!vramPath.value) return "";
  return `${vramPath.value} L600,122 L0,122 Z`;
});

const utilPath = computed(() => {
  const arr = samples.value;
  if (arr.length < 2) return "";
  const w = 600;
  const h = 122;
  return arr
    .map((p, i) => {
      const x = (i / (arr.length - 1)) * w;
      const ratio = Math.min(1, Math.max(0, p.gpu_util_pct) / 100);
      const y = h - Math.max(4, Math.min(h - 8, ratio * (h - 14)));
      return `${i === 0 ? "M" : "L"}${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join(" ");
});
</script>

<template>
  <div class="view-root scroll-y" style="gap: 14px">
    <!-- Top 2-Column Hardware Grid -->
    <div class="telemetry-grid">
      <!-- Left: VRAM Bar + Triple KPI + SVG Dual Waveform -->
      <div class="meter-card glass-card">
        <div class="meter-head">
          <div>
            <div class="meter-title">显存占用</div>
            <div class="meter-sub">
              {{
                latest
                  ? `${latest.name || "GPU"} · ${(latest.mem_used_mb / 1024).toFixed(1)} / ${(latest.mem_total_mb / 1024).toFixed(1)} GiB`
                  : "等待采样..."
              }}
              · {{ runningModels.length ? `运行中: ${runningModels.join(", ")}` : "空闲" }}
            </div>
          </div>
          <span :class="['tag', Number(vramPct) >= 85 ? '' : 'is-gpu']" style="font-size: 11px">
            {{ vramPct }}%
          </span>
        </div>

        <div class="segment-bar" aria-label="显存占用">
          <span
            v-for="idx in 24"
            :key="idx"
            :class="[
              'seg',
              idx - 1 < litVramSegments
                ? idx - 1 >= 19
                  ? 'is-lit hot'
                  : idx - 1 >= 14
                    ? 'is-lit warn'
                    : 'is-lit ok'
                : '',
            ]"
          ></span>
        </div>

        <div class="kpi-triple">
          <div class="kpi-box">
            <div class="kpi-box-label">最近 Decode 速率</div>
            <div class="kpi-box-value" style="color: var(--accent)">
              {{ latestAct?.tokens_per_second ? latestAct.tokens_per_second.toFixed(1) : "-" }}
              <span class="kpi-box-unit">tok/s</span>
            </div>
          </div>
          <div class="kpi-box">
            <div class="kpi-box-label">最近 Prefill 速率</div>
            <div class="kpi-box-value">
              {{ latestAct?.prompt_tokens_per_second ? fmtInt(Math.round(latestAct.prompt_tokens_per_second)) : "-" }}
              <span class="kpi-box-unit">tok/s</span>
            </div>
          </div>
          <div class="kpi-box">
            <div class="kpi-box-label">请求次数 / 输出</div>
            <div class="kpi-box-value">
              {{ fmtInt(stats.total_requests || 0) }}
              <span class="kpi-box-unit">次 · {{ fmtInt(stats.total_output_tokens || 0) }} tok</span>
            </div>
          </div>
        </div>

        <div class="chart-wrap">
          <div class="chart-legend">
            <span>显存与 GPU 利用率（最近 {{ samples.length }} 个采样点）</span>
            <div class="legend-dots">
              <span class="legend-dot"><i style="background: var(--accent)"></i>显存 (%)</span>
              <span class="legend-dot"><i style="background: var(--accent-2)"></i>核心利用率 (%)</span>
            </div>
          </div>
          <svg viewBox="0 0 600 132" width="100%" height="132" preserveAspectRatio="none">
            <g stroke="rgba(148,163,184,0.14)" stroke-width="1">
              <line x1="0" y1="28" x2="600" y2="28" />
              <line x1="0" y1="66" x2="600" y2="66" />
              <line x1="0" y1="104" x2="600" y2="104" />
            </g>
            <path v-if="vramArea" :d="vramArea" fill="var(--accent-soft)" />
            <path
              v-if="utilPath"
              :d="utilPath"
              fill="none"
              stroke="var(--accent-2)"
              stroke-width="2"
              stroke-linejoin="round"
              stroke-linecap="round"
            />
            <path
              v-if="vramPath"
              :d="vramPath"
              fill="none"
              stroke="var(--accent)"
              stroke-width="2.4"
              stroke-linejoin="round"
              stroke-linecap="round"
            />
          </svg>
        </div>
      </div>

      <!-- Right: Load Dial + Power/RAM + System Spec -->
      <div class="meter-card glass-card">
        <div class="meter-head">
          <div>
            <div class="meter-title">整机负载</div>
            <div class="meter-sub">
              {{ latest ? `Util ${latest.gpu_util_pct}% · ${latest.power_draw_w.toFixed(1)} W` : "等待采样..." }}
            </div>
          </div>
          <span class="concept-tag">GPU 负载</span>
        </div>

        <div class="vu-dial-box">
          <svg viewBox="0 0 230 118" width="208" height="104" aria-label="GPU 负载">
            <path
              d="M 24 98 A 92 92 0 0 1 206 98"
              fill="none"
              stroke="rgba(148,163,184,0.24)"
              stroke-width="10"
              stroke-linecap="round"
            />
            <path
              d="M 160 32 A 92 92 0 0 1 206 98"
              fill="none"
              stroke="var(--accent)"
              stroke-width="10"
              stroke-linecap="round"
              opacity="0.65"
            />
            <g stroke="var(--text-dim)" stroke-width="1.3">
              <line x1="28" y1="92" x2="36" y2="87" />
              <line x1="52" y1="53" x2="58" y2="60" />
              <line x1="90" y1="26" x2="93" y2="35" />
              <line x1="115" y1="20" x2="115" y2="30" />
              <line x1="142" y1="26" x2="139" y2="35" />
              <line x1="178" y1="53" x2="172" y2="60" />
              <line x1="202" y1="92" x2="194" y2="87" />
            </g>
            <text x="26" y="110" fill="var(--text-dim)" font-size="9" font-family="monospace">0%</text>
            <text x="100" y="45" fill="var(--muted)" font-size="9" font-family="monospace">GPU LOAD</text>
            <text x="190" y="110" fill="var(--accent)" font-size="9" font-family="monospace">100%</text>
            <g class="vu-needle" :style="{ transform: vuNeedleTransform }">
              <line x1="115" y1="104" x2="115" y2="26" stroke="var(--accent)" stroke-width="2.4" stroke-linecap="round" />
            </g>
            <circle cx="115" cy="104" r="7" fill="var(--text)" />
            <circle cx="115" cy="104" r="3" fill="var(--accent)" />
          </svg>

          <div style="display: flex; flex-direction: column; gap: 8px; flex: 1; min-width: 0">
            <div class="kpi-box">
              <div class="kpi-box-label">功耗 / 温度风扇</div>
              <div class="kpi-box-value" style="font-size: 16.5px">
                {{ latest ? `${latest.power_draw_w.toFixed(0)} W` : "-" }}
                <span class="kpi-box-unit">
                  {{ latest?.temperature_c !== undefined ? `${latest.temperature_c}°C` : "" }}
                  {{ latest?.fan_speed_pct !== undefined ? ` · ${latest.fan_speed_pct}%` : "" }}
                </span>
              </div>
            </div>
            <div class="kpi-box">
              <div class="kpi-box-label">系统内存 / 累计输入</div>
              <div class="kpi-box-value" style="font-size: 16.5px">
                {{ ramGiB }} GiB
                <span class="kpi-box-unit">{{ fmtInt(stats.total_input_tokens || 0) }} in</span>
              </div>
            </div>
          </div>
        </div>

        <div class="oled-screen selectable">
          <div><span class="oled-k">GPU   :</span> {{ latest?.name || "-" }}</div>
          <div><span class="oled-k">CPU   :</span> {{ hardware.cpu?.model || "-" }}</div>
          <div><span class="oled-k">Cores :</span> {{ hardware.cpu ? `${hardware.cpu.physical_core_count}C / ${hardware.cpu.logical_thread_count}T` : "-" }}</div>
          <div><span class="oled-k">RAM   :</span> {{ ramGiB }} GiB DDR5 · {{ hardware.operating_system?.name || "Windows" }}</div>
        </div>
      </div>
    </div>

    <!-- Bottom: Inference Activity Ledger -->
    <div class="meter-card glass-card">
      <div class="meter-head">
        <div>
          <div class="meter-title">推理速度记录</div>
          <div class="meter-sub">本会话请求速率与耗时</div>
        </div>
        <span class="tag">{{ activity.length }} 条</span>
      </div>

      <div v-if="activity.length" style="overflow-x: auto">
        <table class="data-table mono">
          <thead>
            <tr>
              <th>模型</th>
              <th>输入 Tokens</th>
              <th>输出 Tokens</th>
              <th>Prefill 速率</th>
              <th>Decode 速率</th>
              <th>总耗时</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="row in activity" :key="row.id">
              <td style="font-weight: 700; color: var(--text)">{{ row.model || "-" }}</td>
              <td>{{ fmtInt(row.input_tokens) }}</td>
              <td>{{ fmtInt(row.output_tokens) }}</td>
              <td>{{ row.prompt_tokens_per_second ? `${row.prompt_tokens_per_second.toFixed(1)} tok/s` : "-" }}</td>
              <td style="color: var(--accent); font-weight: 700">
                {{ row.tokens_per_second ? `${row.tokens_per_second.toFixed(1)} tok/s` : "-" }}
              </td>
              <td>{{ row.duration_ms ? `${(row.duration_ms / 1000).toFixed(2)} s` : "-" }}</td>
            </tr>
          </tbody>
        </table>
      </div>
      <div v-else class="oled-screen muted">
        暂无推理记录。
      </div>
    </div>
  </div>
</template>

<style scoped>
.telemetry-grid {
  display: grid;
  grid-template-columns: 1.35fr 1fr;
  gap: 14px;
}

@media (max-width: 980px) {
  .telemetry-grid {
    grid-template-columns: 1fr;
  }
}

.meter-card {
  padding: 15px 17px;
  display: flex;
  flex-direction: column;
  gap: 13px;
}

.meter-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
}

.meter-title {
  font-size: 13.5px;
  font-weight: 700;
}

.meter-sub {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--muted);
  margin-top: 2px;
}

.segment-bar {
  display: grid;
  grid-template-columns: repeat(24, minmax(0, 1fr));
  gap: 4px;
  padding: 9px 10px;
  border-radius: calc(var(--panel-radius) - 1px);
  background: var(--panel-recess);
  border: 1px solid var(--panel-border);
  box-shadow: inset 0 2px 6px rgba(0, 0, 0, 0.42);
}

:root[data-theme="ceramic-arch"] .segment-bar,
:root[data-theme="daylight"] .segment-bar {
  box-shadow: inset 0 2px 4px rgba(24, 20, 14, 0.08);
}

.seg {
  height: 20px;
  border-radius: 3px;
  background: rgba(140, 150, 165, 0.16);
  transition: all 0.25s ease;
}

:root[data-theme="liquid-mercury"] .seg,
:root[data-theme="liquid-glass"] .seg {
  border-radius: 999px;
  height: 18px;
}

.seg.is-lit.ok {
  background: var(--ok);
  box-shadow: 0 0 8px rgba(16, 185, 129, 0.45);
}

.seg.is-lit.warn {
  background: var(--warn);
  box-shadow: 0 0 8px rgba(245, 158, 11, 0.45);
}

.seg.is-lit.hot {
  background: var(--accent);
  box-shadow: 0 0 10px var(--accent-glow);
}

.kpi-triple {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 10px;
}

.kpi-box {
  padding: 10px 12px;
  border-radius: var(--panel-radius);
  background: var(--panel-recess);
  border: 1px solid var(--panel-border);
  box-shadow: inset 0 1px 4px rgba(0, 0, 0, 0.28);
}

:root[data-theme="ceramic-arch"] .kpi-box,
:root[data-theme="daylight"] .kpi-box {
  box-shadow: inset 0 1px 3px rgba(24, 20, 14, 0.06);
}

.kpi-box-label {
  font-size: 11px;
  color: var(--muted);
}

.kpi-box-value {
  font-family: var(--font-mono);
  font-size: 19px;
  font-weight: 700;
  margin-top: 3px;
  color: var(--text);
  font-variant-numeric: tabular-nums;
}

.kpi-box-unit {
  font-size: 10.5px;
  font-weight: 500;
  color: var(--text-dim);
  margin-left: 3px;
}

.chart-wrap {
  padding: 10px 12px;
  border-radius: var(--panel-radius);
  background: var(--panel-recess);
  border: 1px solid var(--panel-border);
}

.chart-legend {
  display: flex;
  justify-content: space-between;
  align-items: center;
  font-family: var(--font-mono);
  font-size: 11px;
  margin-bottom: 6px;
  color: var(--muted);
}

.legend-dots {
  display: flex;
  gap: 12px;
}

.legend-dot {
  display: inline-flex;
  align-items: center;
  gap: 5px;
}

.legend-dot i {
  width: 8px;
  height: 8px;
  border-radius: 999px;
  display: inline-block;
}

.vu-dial-box {
  padding: 12px 14px;
  border-radius: var(--panel-radius);
  background: var(--panel-recess);
  border: 1px solid var(--panel-border);
  box-shadow: inset 0 2px 10px rgba(0, 0, 0, 0.45);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}

:root[data-theme="ceramic-arch"] .vu-dial-box,
:root[data-theme="daylight"] .vu-dial-box {
  box-shadow: inset 0 2px 5px rgba(24, 20, 14, 0.08);
}

.vu-needle {
  transform-origin: 115px 104px;
  transition: transform 0.45s var(--ease-spring);
}

.oled-k {
  color: var(--text-dim);
  white-space: pre;
}

.data-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 12px;
}

.data-table th,
.data-table td {
  text-align: left;
  padding: 8px 10px;
  border-bottom: 1px solid var(--panel-border);
}

.data-table th {
  color: var(--muted);
  font-weight: 600;
}
</style>
