use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

fn default_true() -> bool { true }
fn default_ver() -> u32 { 4 }

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Mode { #[default] Auto, Fixed, Solar, Off }

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action { #[default] Sleep, Hibernate, Lock, Shutdown, Restart, ScreenOff }

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct PowerCfg { stay_awake: bool, keep_display: bool, battery_threshold: u8, #[serde(default = "default_true")] ac_only: bool }

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct IdleCfg { enabled: bool, timeout_min: u32, warning_sec: u32, action: Action, fullscreen_pause: bool }

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct ThemeCfg { enabled: bool, mode: Mode, light_time: String, dark_time: String, lat: f64, lon: f64, dwm_fix: bool }

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct HudCfg { lock_hud: bool, key_cast: bool, style: String, size: String, anchor: String, duration_ms: u32, max_history: u8 }

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct CtxRule { id: String, title: String, command: String, scope: String, #[serde(default = "default_true")] enabled: bool, #[serde(skip_serializing_if = "Vec::is_empty")] exts: Vec<String> }

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct CtxCfg { enabled: bool, copy_path: bool, copy_tree: bool, tree_depth: u8, rules: Vec<CtxRule> }

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct AutoRule { id: String, name: String, #[serde(rename = "match")] expr: String, action: Action, #[serde(default = "default_true")] enabled: bool, days: Vec<u8> }

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct AutoCfg { enabled: bool, rules: Vec<AutoRule> }

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct RepoItem { id: String, owner: String, repo: String, branch: String, pinned: bool, #[serde(skip_serializing_if = "Option::is_none")] local_path: Option<String>, #[serde(skip_serializing_if = "Option::is_none")] installed: Option<String> }

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct MonitorCfg { enabled: bool, check_on_open: bool, interval_hours: u32, repos: Vec<RepoItem> }

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct HostGroup { id: String, name: String, url: String, #[serde(default = "default_true")] enabled: bool, lines: Vec<String> }

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct HostsCfg { enabled: bool, write_mode: String, groups: Vec<HostGroup> }

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct AccelNode { name: String, prefix: String, #[serde(default = "default_true")] enabled: bool }

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct GithubCfg { accel_enabled: bool, fallback_direct: bool, nodes: Vec<AccelNode> }

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct AppCfg {
    #[serde(default = "default_ver")]
    schema_version: u32,
    language: String,
    power: PowerCfg,
    idle: IdleCfg,
    theme: ThemeCfg,
    hud: HudCfg,
    ctx: CtxCfg,
    auto: AutoCfg,
    monitor: MonitorCfg,
    hosts: HostsCfg,
    github: GithubCfg,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    extensions: BTreeMap<String, toml::Value>,
}

fn main() {
    let input = std::env::args().nth(1).unwrap_or_else(|| "schema_version = 4\nlanguage = \"zh-CN\"\n".into());
    let cfg: AppCfg = toml::from_str(&input).unwrap_or_default();
    let t = toml::to_string_pretty(&cfg).unwrap();
    let j = serde_json::to_string_pretty(&cfg).unwrap();
    let cfg2: AppCfg = serde_json::from_str(&j).unwrap_or_default();
    let j2 = serde_json::to_string(&cfg2).unwrap();
    println!("{} {} {}", t.len(), j.len(), j2.len());
}
