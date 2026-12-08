import type { AppearanceSettings, ThemePreset } from "../types";

export interface ThemePresetMeta {
  id: ThemePreset;
  group: "craft" | "classic";
  name: string;
  shortName: string;
  desc: string;
  swatch: string;
  defaultAccent: string;
  footerLabel: string;
  vuLabel: string;
}

export const THEME_PRESETS: ThemePresetMeta[] = [
  {
    id: "swiss-optical",
    group: "craft",
    name: "瑞士光学精密仪 Swiss Optical",
    shortName: "A · 瑞士光学精密仪",
    desc: "枪灰阳极铝框 × 1px 准星标尺 × 光学分段刻度",
    swatch: "linear-gradient(135deg,#1f242c,#ff5a1f)",
    defaultAccent: "#FF5A1F",
    footerLabel: "SWISS OPTICAL DECK",
    vuLabel: "OPTICAL BAR",
  },
  {
    id: "liquid-mercury",
    group: "craft",
    name: "液态水银玻璃 Liquid Mercury",
    shortName: "B · 液态水银玻璃",
    desc: "高透棱镜折射高光 × 流体光晕 × 艺术折射壁纸",
    swatch: "linear-gradient(135deg,#1c3154,#7dd3fc 58%,#c084fc)",
    defaultAccent: "#7DD3FC",
    footerLabel: "LIQUID GLASS ATELIER",
    vuLabel: "PRISM FLOW",
  },
  {
    id: "studio-console",
    group: "craft",
    name: "Hi-Fi 工作室控台 Studio Console",
    shortName: "C · Hi-Fi 工作室控台",
    desc: "拉丝机架螺钉 × 琥珀机械 VU 表头 × 内凹 OLED 屏",
    swatch: "linear-gradient(135deg,#2b2b30,#e6b35a)",
    defaultAccent: "#E6B35A",
    footerLabel: "STUDIO HARDWARE CONSOLE",
    vuLabel: "ANALOG VU",
  },
  {
    id: "ceramic-arch",
    group: "craft",
    name: "象牙白陶建筑感 Ceramic Arch",
    shortName: "D · 象牙白陶建筑感",
    desc: "博朗哑光白瓷机身 × 声学圆孔矩阵 × 温润日光光影",
    swatch: "linear-gradient(135deg,#f8f6f0,#ea580c)",
    defaultAccent: "#EA580C",
    footerLabel: "CERAMIC ARCHITECTURAL",
    vuLabel: "CERAMIC DIAL",
  },
  {
    id: "obsidian",
    group: "classic",
    name: "曜石深邃 Obsidian",
    shortName: "曜石深邃",
    desc: "高对比深色控制台，长时间专注不刺眼",
    swatch: "linear-gradient(135deg,#0b1120,#38bdf8)",
    defaultAccent: "#38BDF8",
    footerLabel: "OBSIDIAN WORKSTATION",
    vuLabel: "SYSTEM VU",
  },
  {
    id: "liquid-glass",
    group: "classic",
    name: "液态玻璃 Liquid Glass",
    shortName: "经典液态玻璃",
    desc: "高透高光边缘与强磨砂层，适配壁纸与透明材质",
    swatch: "linear-gradient(135deg,#1e3a5f,#a78bfa)",
    defaultAccent: "#38BDF8",
    footerLabel: "CLASSIC LIQUID GLASS",
    vuLabel: "GLASS VU",
  },
  {
    id: "aurora",
    group: "classic",
    name: "极光蓝夜 Aurora",
    shortName: "极光蓝夜",
    desc: "深海青绿微光层次，冷静且富未来感",
    swatch: "linear-gradient(135deg,#07141f,#10b981)",
    defaultAccent: "#34D399",
    footerLabel: "AURORA NIGHT",
    vuLabel: "AURORA VU",
  },
  {
    id: "daylight",
    group: "classic",
    name: "晴昼白陶 Daylight",
    shortName: "晴昼白陶",
    desc: "明亮柔和纸感卡片，适配日间高光办公",
    swatch: "linear-gradient(135deg,#f1f5f9,#0ea5e9)",
    defaultAccent: "#0284C7",
    footerLabel: "DAYLIGHT PAPER",
    vuLabel: "DAYLIGHT VU",
  },
];

/** Apply cohesive accent, opacity, art backdrop, and material defaults for a theme preset. */
export function applyThemePresetDefaults(
  appearance: AppearanceSettings,
  theme: ThemePreset
): void {
  const meta = THEME_PRESETS.find((t) => t.id === theme);
  appearance.theme = theme;
  appearance.accentColor = meta?.defaultAccent ?? "#38BDF8";

  if (theme === "liquid-mercury") {
    appearance.material = "solid";
    appearance.glassOpacity = 0.58;
    appearance.blurPx = 28;
    if (!appearance.wallpaperPath) {
      appearance.artBackdrop = true;
    }
  } else if (theme === "liquid-glass") {
    appearance.glassOpacity = 0.56;
    appearance.blurPx = 26;
    if (!appearance.wallpaperPath) {
      appearance.material = "acrylic";
    } else {
      appearance.material = "solid";
    }
  } else if (theme === "swiss-optical") {
    appearance.material = "solid";
    appearance.glassOpacity = 0.92;
    appearance.blurPx = 12;
    appearance.artBackdrop = false;
  } else if (theme === "studio-console") {
    appearance.material = "solid";
    appearance.glassOpacity = 0.94;
    appearance.blurPx = 12;
    appearance.artBackdrop = false;
  } else if (theme === "ceramic-arch") {
    appearance.material = "solid";
    appearance.glassOpacity = 0.94;
    appearance.blurPx = 18;
    appearance.artBackdrop = false;
  } else if (theme === "daylight") {
    appearance.material = "solid";
    appearance.glassOpacity = 0.84;
    appearance.artBackdrop = false;
  } else if (theme === "aurora") {
    appearance.material = "solid";
    appearance.glassOpacity = 0.72;
    appearance.artBackdrop = false;
  } else {
    appearance.material = "solid";
    appearance.glassOpacity = 0.74;
    appearance.artBackdrop = false;
  }
}
