use serde_json::{Map as JsonMap, Value as JsonValue};
use serde_yaml::Value as YamlValue;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct ModelConfig {
    pub id: String,
    pub engine: String,
    pub name: String,
    pub description: String,
    pub capabilities: JsonValue,
    pub metadata: JsonValue,
    pub env: Vec<(String, String)>,
    pub cmd: String,
    pub proxy: String,
    pub use_model_name: String,
    pub aliases: Vec<String>,
    pub check_endpoint: String,
    pub ttl: Option<u64>,
    pub strip_params: Vec<String>,
    pub set_params: JsonMap<String, JsonValue>,
}

#[derive(Debug, Clone)]
pub struct GroupConfig {
    pub swap: bool,
    pub exclusive: bool,
    pub persistent: bool,
    pub members: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct GatewayConfig {
    pub health_check_timeout_secs: u64,
    pub global_ttl_secs: u64,
    pub unload_timeout_secs: u64,
    pub start_port: u16,
    pub send_loading_state: bool,
    pub include_aliases_in_list: bool,
    pub max_request_body_mb: usize,
    pub log_level: String,
    pub macros: Vec<(String, String)>,
    pub models: Vec<(String, ModelConfig)>,
    pub groups: HashMap<String, GroupConfig>,
    pub alias_map: HashMap<String, String>,
    pub model_to_groups: HashMap<String, Vec<String>>,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            health_check_timeout_secs: 300,
            global_ttl_secs: 300,
            unload_timeout_secs: 25,
            start_port: 18201,
            send_loading_state: false,
            include_aliases_in_list: true,
            max_request_body_mb: 384,
            log_level: "info".to_string(),
            macros: Vec::new(),
            models: Vec::new(),
            groups: HashMap::new(),
            alias_map: HashMap::new(),
            model_to_groups: HashMap::new(),
        }
    }
}

fn yaml_to_json(val: &YamlValue) -> JsonValue {
    match val {
        YamlValue::Null => JsonValue::Null,
        YamlValue::Bool(b) => JsonValue::Bool(*b),
        YamlValue::Number(n) => {
            if let Some(i) = n.as_i64() {
                JsonValue::from(i)
            } else if let Some(u) = n.as_u64() {
                JsonValue::from(u)
            } else if let Some(f) = n.as_f64() {
                serde_json::Number::from_f64(f)
                    .map(JsonValue::Number)
                    .unwrap_or(JsonValue::Null)
            } else {
                JsonValue::Null
            }
        }
        YamlValue::String(s) => JsonValue::String(s.clone()),
        YamlValue::Sequence(seq) => JsonValue::Array(seq.iter().map(yaml_to_json).collect()),
        YamlValue::Mapping(map) => {
            let mut out = JsonMap::new();
            for (k, v) in map {
                let key = match k {
                    YamlValue::String(s) => s.clone(),
                    other => serde_yaml::to_string(other)
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                };
                out.insert(key, yaml_to_json(v));
            }
            JsonValue::Object(out)
        }
        YamlValue::Tagged(tagged) => yaml_to_json(&tagged.value),
    }
}

fn map_get<'a>(map: &'a serde_yaml::Mapping, key: &str) -> Option<&'a YamlValue> {
    map.get(YamlValue::String(key.to_string()))
}

fn as_u64(val: Option<&YamlValue>) -> Option<u64> {
    match val? {
        YamlValue::Number(n) => n.as_u64().or_else(|| n.as_i64().filter(|&v| v >= 0).map(|v| v as u64)),
        YamlValue::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    }
}

fn as_bool(val: Option<&YamlValue>) -> Option<bool> {
    match val? {
        YamlValue::Bool(b) => Some(*b),
        YamlValue::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Some(true),
            "false" | "0" | "no" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn as_str(val: Option<&YamlValue>) -> Option<String> {
    match val? {
        YamlValue::String(s) => Some(s.clone()),
        YamlValue::Number(n) => Some(n.to_string()),
        YamlValue::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn as_str_list(val: Option<&YamlValue>) -> Vec<String> {
    match val {
        Some(YamlValue::Sequence(seq)) => seq
            .iter()
            .filter_map(|item| as_str(Some(item)))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        Some(YamlValue::String(s)) => s
            .split(',')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

fn parse_env(val: Option<&YamlValue>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    match val {
        Some(YamlValue::Sequence(seq)) => {
            for item in seq {
                if let Some(raw) = as_str(Some(item)) {
                    if let Some((k, v)) = raw.split_once('=') {
                        let key = k.trim().to_string();
                        if !key.is_empty() {
                            out.push((key, v.to_string()));
                        }
                    }
                } else if let YamlValue::Mapping(m) = item {
                    for (k, v) in m {
                        if let Some(key) = as_str(Some(k)) {
                            out.push((key.trim().to_string(), as_str(Some(v)).unwrap_or_default()));
                        }
                    }
                }
            }
        }
        Some(YamlValue::Mapping(map)) => {
            for (k, v) in map {
                if let Some(key) = as_str(Some(k)) {
                    out.push((key.trim().to_string(), as_str(Some(v)).unwrap_or_default()));
                }
            }
        }
        _ => {}
    }
    out
}

pub fn expand_macros(raw: &str, macros: &HashMap<String, String>) -> String {
    let mut cur = raw.to_string();
    for _ in 0..8 {
        let mut changed = false;
        let mut next = cur.clone();
        for (k, v) in macros {
            let token = format!("${{{k}}}");
            if next.contains(&token) {
                next = next.replace(&token, v);
                changed = true;
            }
        }
        cur = next;
        if !changed {
            break;
        }
    }
    cur
}

/// Tokenizes a Windows/POSIX multiline CLI command without mangling Windows backslashes.
pub fn split_command_tokens(cmd: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut in_token = false;

    for ch in cmd.chars() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                cur.push(ch);
            }
            continue;
        }

        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            in_token = true;
        } else if ch.is_whitespace() {
            if in_token {
                tokens.push(std::mem::take(&mut cur));
                in_token = false;
            }
        } else {
            cur.push(ch);
            in_token = true;
        }
    }

    if let Some(q) = quote {
        return Err(format!("命令中存在未闭合引号 ({q})"));
    }
    if in_token {
        tokens.push(cur);
    }
    Ok(tokens)
}

fn parse_groups_map(map: &serde_yaml::Mapping, out: &mut HashMap<String, GroupConfig>) {
    for (k, v) in map {
        let Some(name) = as_str(Some(k)) else {
            continue;
        };
        let name = name.trim().to_string();
        if name.is_empty() {
            continue;
        }
        let YamlValue::Mapping(gm) = v else {
            continue;
        };
        let swap = as_bool(map_get(gm, "swap")).unwrap_or(true);
        let exclusive = as_bool(map_get(gm, "exclusive")).unwrap_or(true);
        let persistent = as_bool(map_get(gm, "persistent")).unwrap_or(false);
        let members = as_str_list(map_get(gm, "members"));
        out.insert(
            name.clone(),
            GroupConfig {
                swap,
                exclusive,
                persistent,
                members,
            },
        );
    }
}

impl GatewayConfig {
    pub fn load_from_file(path: &Path) -> Result<Self, String> {
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("读取网关配置文件失败 ({}): {e}", path.display()))?;
        let clean = raw.trim_start_matches('\u{feff}');
        Self::parse_yaml_str(clean)
    }

    pub fn parse_yaml_str(raw: &str) -> Result<Self, String> {
        let doc: YamlValue =
            serde_yaml::from_str(raw).map_err(|e| format!("YAML 语法解析失败: {e}"))?;
        let root = doc
            .as_mapping()
            .ok_or_else(|| "gateway.yaml 根节点必须是映射对象".to_string())?;

        let mut cfg = GatewayConfig::default();

        if let Some(v) = as_u64(map_get(root, "healthCheckTimeout")) {
            cfg.health_check_timeout_secs = v.max(5);
        }
        if let Some(v) = as_u64(map_get(root, "globalTTL")) {
            cfg.global_ttl_secs = v;
        }
        if let Some(v) = as_u64(map_get(root, "unloadTimeout")) {
            cfg.unload_timeout_secs = v.max(1);
        }
        if let Some(v) = as_u64(map_get(root, "startPort")) {
            let port = u16::try_from(v).map_err(|_| format!("startPort 超出端口范围: {v}"))?;
            if port < 1024 {
                return Err(format!("startPort 需大于或等于 1024，当前为 {port}"));
            }
            cfg.start_port = port;
        }
        if let Some(v) = as_bool(map_get(root, "sendLoadingState")) {
            cfg.send_loading_state = v;
        }
        if let Some(v) = as_bool(map_get(root, "includeAliasesInList")) {
            cfg.include_aliases_in_list = v;
        }
        if let Some(v) = as_u64(map_get(root, "maxRequestBodyMB")) {
            cfg.max_request_body_mb = (v as usize).max(1);
        }
        if let Some(v) = as_str(map_get(root, "logLevel")) {
            if !v.trim().is_empty() {
                cfg.log_level = v.trim().to_string();
            }
        }

        let mut macro_lookup: HashMap<String, String> = HashMap::new();
        if let Some(YamlValue::Mapping(mm)) = map_get(root, "macros") {
            for (k, v) in mm {
                let Some(key) = as_str(Some(k)) else {
                    continue;
                };
                let key = key.trim().to_string();
                let val = as_str(Some(v)).unwrap_or_default().trim().to_string();
                if !key.is_empty() {
                    macro_lookup.insert(key.clone(), val.clone());
                    cfg.macros.push((key, val));
                }
            }
        }

        let mut seen_ids = HashSet::new();
        let Some(YamlValue::Mapping(models_map)) = map_get(root, "models") else {
            return Err("gateway.yaml 缺少有效的 `models` 映射节".to_string());
        };

        for (k, v) in models_map {
            let Some(id_raw) = as_str(Some(k)) else {
                continue;
            };
            let id = id_raw.trim().to_string();
            if id.is_empty() {
                return Err("存在空白模型 ID".to_string());
            }
            if !seen_ids.insert(id.clone()) {
                return Err(format!("存在重复模型 ID: {id}"));
            }
            let YamlValue::Mapping(mm) = v else {
                return Err(format!("模型 `{id}` 配置必须是映射对象"));
            };

            let engine = as_str(map_get(mm, "engine"))
                .unwrap_or_default()
                .trim()
                .to_string();
            let name = as_str(map_get(mm, "name"))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| id.clone());
            let description = as_str(map_get(mm, "description")).unwrap_or_default().trim().to_string();
            let capabilities = map_get(mm, "capabilities")
                .map(yaml_to_json)
                .unwrap_or(JsonValue::Null);
            let metadata = map_get(mm, "metadata")
                .map(yaml_to_json)
                .unwrap_or(JsonValue::Null);
            let env = parse_env(map_get(mm, "env"));

            let raw_cmd = as_str(map_get(mm, "cmd")).unwrap_or_default().trim().to_string();
            let cmd = if raw_cmd.is_empty() {
                String::new()
            } else {
                expand_macros(&raw_cmd, &macro_lookup)
            };
            let proxy = as_str(map_get(mm, "proxy"))
                .unwrap_or_default()
                .trim()
                .trim_end_matches('/')
                .to_string();

            if cmd.is_empty() && proxy.is_empty() {
                return Err(format!("模型 `{id}` 既未配置启动命令 `cmd` 也未配置外部 `proxy`"));
            }
            if !cmd.is_empty() {
                let sample = cmd.replace("${PORT}", "18201");
                let toks = split_command_tokens(&sample)
                    .map_err(|e| format!("模型 `{id}` 启动命令语法错误: {e}"))?;
                if toks.is_empty() {
                    return Err(format!("模型 `{id}` 的 `cmd` 解析结果为空"));
                }
            }
            if !proxy.is_empty() && !proxy.starts_with("http://") && !proxy.starts_with("https://") {
                return Err(format!("模型 `{id}` 的 `proxy` 必须以 http:// 或 https:// 开头"));
            }

            let use_model_name = as_str(map_get(mm, "useModelName"))
                .unwrap_or_default()
                .trim()
                .to_string();
            let aliases = as_str_list(map_get(mm, "aliases"));
            let check_endpoint = as_str(map_get(mm, "checkEndpoint"))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "/health".to_string());
            let ttl = as_u64(map_get(mm, "ttl"));

            let mut strip_params = Vec::new();
            let mut set_params = JsonMap::new();
            if let Some(YamlValue::Mapping(fm)) = map_get(mm, "filters") {
                strip_params = as_str_list(map_get(fm, "stripParams"));
                if let Some(YamlValue::Mapping(sm)) = map_get(fm, "setParams") {
                    for (sk, sv) in sm {
                        if let Some(sks) = as_str(Some(sk)) {
                            set_params.insert(sks.trim().to_string(), yaml_to_json(sv));
                        }
                    }
                }
            }

            cfg.alias_map.insert(id.clone(), id.clone());
            cfg.alias_map.insert(id.to_ascii_lowercase(), id.clone());
            for al in &aliases {
                if let Some(existing) = cfg.alias_map.get(al) {
                    if existing != &id {
                        return Err(format!("别名 `{al}` 同时指向模型 `{existing}` 与 `{id}`"));
                    }
                }
                cfg.alias_map.insert(al.clone(), id.clone());
                cfg.alias_map.insert(al.to_ascii_lowercase(), id.clone());
            }

            cfg.models.push((
                id.clone(),
                ModelConfig {
                    id,
                    engine,
                    name,
                    description,
                    capabilities,
                    metadata,
                    env,
                    cmd,
                    proxy,
                    use_model_name,
                    aliases,
                    check_endpoint,
                    ttl,
                    strip_params,
                    set_params,
                },
            ));
        }

        if let Some(YamlValue::Mapping(gm)) = map_get(root, "groups") {
            parse_groups_map(gm, &mut cfg.groups);
        }
        if let Some(YamlValue::Mapping(routing)) = map_get(root, "routing") {
            if let Some(YamlValue::Mapping(router)) = map_get(routing, "router") {
                if let Some(YamlValue::Mapping(settings)) = map_get(router, "settings") {
                    if let Some(YamlValue::Mapping(gm)) = map_get(settings, "groups") {
                        parse_groups_map(gm, &mut cfg.groups);
                    }
                }
            }
        }

        let valid_ids: HashSet<String> = cfg.models.iter().map(|(id, _)| id.clone()).collect();
        for (group_name, group) in &cfg.groups {
            for member in &group.members {
                if !valid_ids.contains(member) {
                    return Err(format!(
                        "路由组 `{group_name}` 引用了不存在的模型 `{member}`"
                    ));
                }
                cfg.model_to_groups
                    .entry(member.clone())
                    .or_default()
                    .push(group_name.clone());
            }
        }

        Ok(cfg)
    }

    pub fn resolve_model(&self, requested: &str) -> Option<&ModelConfig> {
        let trimmed = requested.trim();
        if trimmed.is_empty() {
            return None;
        }
        let target = self
            .alias_map
            .get(trimmed)
            .or_else(|| self.alias_map.get(&trimmed.to_ascii_lowercase()))?;
        self.models
            .iter()
            .find(|(id, _)| id == target)
            .map(|(_, m)| m)
    }

    pub fn effective_ttl_secs(&self, model: &ModelConfig) -> u64 {
        model.ttl.unwrap_or(self.global_ttl_secs)
    }

    pub fn exclusive_peers(&self, model_id: &str) -> Vec<String> {
        let mut peers = HashSet::new();
        if let Some(gnames) = self.model_to_groups.get(model_id) {
            for gname in gnames {
                if let Some(group) = self.groups.get(gname) {
                    if (group.exclusive || group.swap) && !group.persistent {
                        for m in &group.members {
                            if m != model_id {
                                peers.insert(m.clone());
                            }
                        }
                    }
                }
            }
        }
        peers.into_iter().collect()
    }
}
