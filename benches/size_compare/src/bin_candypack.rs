use std::collections::BTreeMap;

use candypack::{CandyPack, Value, json, toml};

fn default_true() -> bool { true }
fn default_ver() -> u32 { 4 }

#[derive(Default, CandyPack)]
#[pack(rename_all = "snake_case")]
enum Mode { #[default] Auto, Fixed, Solar, Off }

#[derive(Default, CandyPack)]
#[pack(rename_all = "snake_case")]
enum Action { #[default] Sleep, Hibernate, Lock, Shutdown, Restart, ScreenOff }

#[derive(Default, CandyPack)]
#[pack(default)]
struct PowerCfg { stay_awake: bool, keep_display: bool, battery_threshold: u8, #[pack(default = "default_true")] ac_only: bool }

#[derive(Default, CandyPack)]
#[pack(default)]
struct IdleCfg { enabled: bool, timeout_min: u32, warning_sec: u32, action: Action, fullscreen_pause: bool }

#[derive(Default, CandyPack)]
#[pack(default)]
struct ThemeCfg { enabled: bool, mode: Mode, light_time: String, dark_time: String, lat: f64, lon: f64, dwm_fix: bool }

#[derive(Default, CandyPack)]
#[pack(default)]
struct HudCfg { lock_hud: bool, key_cast: bool, style: String, size: String, anchor: String, duration_ms: u32, max_history: u8 }

#[derive(Default, CandyPack)]
#[pack(default)]
struct CtxRule { id: String, title: String, command: String, scope: String, #[pack(default = "default_true")] enabled: bool, #[pack(skip_serializing_if = "Vec::is_empty")] exts: Vec<String> }

#[derive(Default, CandyPack)]
#[pack(default)]
struct CtxCfg { enabled: bool, copy_path: bool, copy_tree: bool, tree_depth: u8, rules: Vec<CtxRule> }

#[derive(Default, CandyPack)]
#[pack(default)]
struct AutoRule { id: String, name: String, #[pack(rename = "match")] expr: String, action: Action, #[pack(default = "default_true")] enabled: bool, days: Vec<u8> }

#[derive(Default, CandyPack)]
#[pack(default)]
struct AutoCfg { enabled: bool, rules: Vec<AutoRule> }

#[derive(Default, CandyPack)]
#[pack(default)]
struct RepoItem { id: String, owner: String, repo: String, branch: String, pinned: bool, #[pack(skip_serializing_if = "Option::is_none")] local_path: Option<String>, #[pack(skip_serializing_if = "Option::is_none")] installed: Option<String> }

#[derive(Default, CandyPack)]
#[pack(default)]
struct MonitorCfg { enabled: bool, check_on_open: bool, interval_hours: u32, repos: Vec<RepoItem> }

#[derive(Default, CandyPack)]
#[pack(default)]
struct HostGroup { id: String, name: String, url: String, #[pack(default = "default_true")] enabled: bool, lines: Vec<String> }

#[derive(Default, CandyPack)]
#[pack(default)]
struct HostsCfg { enabled: bool, write_mode: String, groups: Vec<HostGroup> }

#[derive(Default, CandyPack)]
#[pack(default)]
struct AccelNode { name: String, prefix: String, #[pack(default = "default_true")] enabled: bool }

#[derive(Default, CandyPack)]
#[pack(default)]
struct GithubCfg { accel_enabled: bool, fallback_direct: bool, nodes: Vec<AccelNode> }

#[derive(Default, CandyPack)]
#[pack(default)]
struct AppCfg {
    #[pack(default = "default_ver")]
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
    #[pack(skip_serializing_if = "BTreeMap::is_empty")]
    extensions: BTreeMap<String, Value>,
}

fn main() {
    let input = std::env::args().nth(1).unwrap_or_else(|| "schema_version = 4\nlanguage = \"zh-CN\"\n".into());
    let cfg: AppCfg = toml::from_str(&input).unwrap_or_default();
    let t = toml::to_string_pretty(&cfg).unwrap();
    let j = json::to_string_pretty(&cfg).unwrap();
    let cfg2: AppCfg = json::from_str(&j).unwrap_or_default();
    let j2 = json::to_string(&cfg2).unwrap();
    println!("{} {} {}", t.len(), j.len(), j2.len());
}
