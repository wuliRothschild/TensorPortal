import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open } from "@tauri-apps/plugin-dialog";
import type {
  AppSettings,
  AutostartResult,
  BackendEngine,
  CapabilityVerificationResult,
  EngineCapability,
  EngineIntrospectionResult,
  EngineProbeReport,
  GatewayStatus,
  GatewayYamlPayload,
  JsonConfigPayload,
  ProbeResult,
  ResolvedGatewayPaths,
  UnifiedEngineInfo,
  WindowMaterial,
} from "../types";

export const bridge = {
  loadSettings: () => invoke<AppSettings>("load_settings"),
  saveSettings: (settings: AppSettings) => invoke<AppSettings>("save_settings", { settings }),
  resolveGatewayPaths: (settings?: AppSettings) =>
    invoke<ResolvedGatewayPaths>("resolve_gateway_paths_cmd", { settings: settings ?? null }),
  applyWindowMaterial: (material: WindowMaterial) =>
    invoke<void>("apply_window_material", { material }),
  readWallpaperDataUrl: (path: string) => invoke<string>("read_wallpaper_data_url", { path }),

  getGatewayStatus: () => invoke<GatewayStatus>("get_gateway_status"),
  startGateway: () => invoke<GatewayStatus>("start_gateway"),
  stopGateway: () => invoke<GatewayStatus>("stop_gateway"),
  restartGateway: () => invoke<GatewayStatus>("restart_gateway"),
  unloadAllModels: () => invoke<void>("unload_all_models"),

  openConfigFile: () => invoke<void>("open_config_file"),
  openPathInExplorer: (path: string) => invoke<void>("open_path_in_explorer", { path }),
  openExternalUrl: (url: string) => invoke<void>("open_external_url", { url }),
  getAppMemoryMb: () => invoke<number>("get_app_memory_mb"),

  getAutostartStatus: () => invoke<boolean>("get_autostart_status"),
  setAutostartEnabled: (enable: boolean) =>
    invoke<AutostartResult>("set_autostart_enabled", { enable }),

  probeEndpoint: (url: string) => invoke<ProbeResult>("probe_endpoint", { url }),
  httpPostJson: (url: string, body: unknown, timeoutSecs?: number) =>
    invoke<{ status: number; body: Record<string, unknown> }>("http_post_json", {
      url,
      body,
      timeoutSecs: timeoutSecs ?? null,
    }),

  /* ------------------------------------------------------------------
   * Unified Engine Registry (live SSOT + overrides + introspection)
   * ----------------------------------------------------------------*/
  listUnifiedEngines: () => invoke<UnifiedEngineInfo[]>("list_unified_engines"),
  setEngineEnabled: (engineId: string, enabled: boolean) =>
    invoke<UnifiedEngineInfo[]>("set_engine_enabled", { engineId, enabled }),
  saveEngineCapabilities: (engineId: string, capabilities: EngineCapability[]) =>
    invoke<UnifiedEngineInfo[]>("save_engine_capabilities", { engineId, capabilities }),
  saveEngineNotes: (engineId: string, notes: string) =>
    invoke<UnifiedEngineInfo[]>("save_engine_notes", { engineId, notes }),
  upsertEngine: (engine: BackendEngine) =>
    invoke<UnifiedEngineInfo[]>("upsert_engine", { engine }),
  removeEngine: (engineId: string) =>
    invoke<UnifiedEngineInfo[]>("remove_engine", { engineId }),

  probeEngineAndCapabilities: (engine: BackendEngine) =>
    invoke<EngineProbeReport>("probe_engine_and_capabilities", { engine }),
  introspectEngineCli: (
    executablePath: string,
    wrapperScriptPath?: string,
    helpFlag?: string,
    versionFlag?: string
  ) =>
    invoke<EngineIntrospectionResult>("introspect_engine_cli", {
      executablePath,
      wrapperScriptPath: wrapperScriptPath || null,
      helpFlag: helpFlag || null,
      versionFlag: versionFlag || null,
    }),
  runCapabilityVerification: (args: {
    method: string;
    url: string;
    jsonBody?: unknown;
    filePath?: string;
    fileField?: string;
    extraForm?: Record<string, string>;
    scriptPath?: string;
    timeoutSecs?: number;
  }) =>
    invoke<CapabilityVerificationResult>("run_capability_verification", {
      method: args.method,
      url: args.url,
      jsonBody: args.jsonBody ?? null,
      filePath: args.filePath ?? null,
      fileField: args.fileField ?? null,
      extraForm: args.extraForm ?? null,
      scriptPath: args.scriptPath ?? null,
      timeoutSecs: args.timeoutSecs ?? null,
    }),

  /* ------------------------------------------------------------------
   * Gateway YAML / engine JSON config (pure-GUI configurator)
   * ----------------------------------------------------------------*/
  readGatewayYaml: () => invoke<GatewayYamlPayload>("read_gateway_yaml"),
  validateAndWriteGatewayYaml: (content: string) =>
    invoke<string>("validate_and_write_gateway_yaml", { content }),
  listEngineJsonConfigs: (dir: string) => invoke<string[]>("list_engine_json_configs", { dir }),
  readJsonConfigFile: (path: string) => invoke<JsonConfigPayload>("read_json_config_file", { path }),
  writeJsonConfigFile: (path: string, value: Record<string, unknown>, indentSpaces?: number) =>
    invoke<string>("write_json_config_file", {
      path,
      value,
      indentSpaces: indentSpaces ?? 1,
    }),

  /* ------------------------------------------------------------------
   * File / directory pickers
   * ----------------------------------------------------------------*/
  pickAnyFile: async (title: string, extensions?: string[]): Promise<string | null> => {
    const picked = await open({
      multiple: false,
      title,
      filters: extensions?.length ? [{ name: "目标文件", extensions }] : undefined,
    });
    return typeof picked === "string" ? picked : null;
  },

  pickDirectory: async (title: string): Promise<string | null> => {
    const picked = await open({
      directory: true,
      multiple: false,
      title,
    });
    return typeof picked === "string" ? picked : null;
  },

  pickImageFile: async (): Promise<string | null> => {
    const picked = await open({
      multiple: false,
      title: "选择背景壁纸图片",
      filters: [{ name: "图片文件", extensions: ["png", "jpg", "jpeg", "webp", "bmp"] }],
    });
    return typeof picked === "string" ? picked : null;
  },

  minimizeWindow: () => getCurrentWindow().minimize(),
  toggleMaximizeWindow: () => getCurrentWindow().toggleMaximize(),
  closeWindow: () => getCurrentWindow().close(),
  isWindowMaximized: () => getCurrentWindow().isMaximized(),

  onGatewayTick: (cb: (status: GatewayStatus) => void): Promise<UnlistenFn> =>
    listen<GatewayStatus>("tp://gateway-tick", (ev) => cb(ev.payload)),
  onAutostartChanged: (cb: (res: AutostartResult) => void): Promise<UnlistenFn> =>
    listen<AutostartResult>("tp://autostart-changed", (ev) => cb(ev.payload)),
};
