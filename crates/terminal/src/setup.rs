//! What Claude Code is given besides the MCP server: the guide every session reads, the FilmCraft
//! skills (as a plugin folder kept in the app's data folder), the MCP servers the user switched on,
//! and the per-project session file that lets a project reopen its own conversation.
//!
//! Everything here lives beside the app's data or next to the project as plain files; the project
//! file itself is never touched, so an unmodified FilmCraft opens the same projects.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// The guide every FilmCraft session of Claude Code reads (appended to its system prompt).
pub const GUIDE: &str = include_str!("../assets/guide.md");

/// The skills FilmCraft ships: folder name and `SKILL.md`.
pub const SKILLS: &[(&str, &str)] = &[
    ("filmcraft-rough-cut", include_str!("../assets/skills/filmcraft-rough-cut/SKILL.md")),
    ("filmcraft-tighten-pacing", include_str!("../assets/skills/filmcraft-tighten-pacing/SKILL.md")),
    ("filmcraft-audio-mix", include_str!("../assets/skills/filmcraft-audio-mix/SKILL.md")),
    ("filmcraft-color-and-look", include_str!("../assets/skills/filmcraft-color-and-look/SKILL.md")),
    ("filmcraft-transitions", include_str!("../assets/skills/filmcraft-transitions/SKILL.md")),
    ("filmcraft-captions-and-delivery", include_str!("../assets/skills/filmcraft-captions-and-delivery/SKILL.md")),
    ("filmcraft-preset-packs", include_str!("../assets/skills/filmcraft-preset-packs/SKILL.md")),
];

/// The folder for the user's own additions: `<config>/claude`.
pub fn user_dir(config_dir: &Path) -> PathBuf {
    config_dir.join("claude")
}

/// Writes the plugin folder (`<config>/claude/plugin`) with the shipped skills and returns it. The
/// user's own skills in `plugin/skills/<name>/SKILL.md` stay; only the shipped names are rewritten.
pub fn write_plugin(config_dir: &Path) -> std::io::Result<PathBuf> {
    let root = user_dir(config_dir).join("plugin");
    let manifest = root.join(".claude-plugin");
    std::fs::create_dir_all(&manifest)?;
    write_if_changed(
        &manifest.join("plugin.json"),
        &serde_json::to_string_pretty(&json!({
            "name": "filmcraft",
            "version": "1.0.0",
            "description": "Skills for editing video in FilmCraft. Add your own under skills/<name>/SKILL.md."
        }))?,
    )?;
    for (name, text) in SKILLS {
        let dir = root.join("skills").join(name);
        std::fs::create_dir_all(&dir)?;
        write_if_changed(&dir.join("SKILL.md"), text)?;
    }
    Ok(root)
}

/// Writes the guide (the shipped one, then the user's `<config>/claude/CLAUDE.md` when there is one)
/// to `target` and returns it.
pub fn write_guide(config_dir: Option<&Path>, target: &Path) -> std::io::Result<PathBuf> {
    let mut text = GUIDE.to_string();
    if let Some(extra) = config_dir.and_then(|d| std::fs::read_to_string(user_dir(d).join("CLAUDE.md")).ok()) {
        text.push_str("\n\n# Your own notes\n\n");
        text.push_str(&extra);
    }
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)?;
    }
    write_if_changed(target, &text)?;
    Ok(target.to_path_buf())
}

fn write_if_changed(file: &Path, text: &str) -> std::io::Result<()> {
    if std::fs::read_to_string(file).is_ok_and(|old| old == text) {
        return Ok(());
    }
    std::fs::write(file, text)
}

// ----- MCP servers the user can switch on -----

/// An MCP server Claude Code could be given besides FilmCraft's own.
#[derive(Clone, Debug, PartialEq)]
pub struct McpServer {
    pub name: String,
    /// The JSON entry (`command`/`args` or `type`/`url`, ...), passed on unchanged.
    pub entry: Value,
    /// Where it was found: "user" (`~/.claude.json`) or "project" (`.mcp.json`).
    pub source: &'static str,
}

impl McpServer {
    /// A one-line description for a list: the command or the address.
    pub fn summary(&self) -> String {
        if let Some(url) = self.entry.get("url").and_then(Value::as_str) {
            return url.to_string();
        }
        let command = self.entry.get("command").and_then(Value::as_str).unwrap_or("?");
        let args: Vec<&str> = self.entry.get("args").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        format!("{command} {}", args.join(" ")).trim().to_string()
    }
}

fn servers_in(file: &Path, source: &'static str, out: &mut Vec<McpServer>) {
    let Some(root) = std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { return };
    let Some(map) = root.get("mcpServers").and_then(Value::as_object) else { return };
    for (name, entry) in map {
        if name != "filmcraft" && entry.is_object() && !out.iter().any(|s| &s.name == name) {
            out.push(McpServer { name: name.clone(), entry: entry.clone(), source });
        }
    }
}

/// The MCP servers Claude Code knows on this computer: the project's `.mcp.json`, then the user's own.
pub fn available_mcp(project_dir: &Path) -> Vec<McpServer> {
    let mut out = Vec::new();
    servers_in(&project_dir.join(".mcp.json"), "project", &mut out);
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        servers_in(&PathBuf::from(home).join(".claude.json"), "user", &mut out);
    }
    out.sort_by_key(|s| s.name.to_lowercase());
    out
}

fn mcp_choice_file(config_dir: &Path) -> PathBuf {
    user_dir(config_dir).join("mcp-enabled.json")
}

/// The names switched on (none by default).
pub fn enabled_mcp(config_dir: &Path) -> Vec<String> {
    std::fs::read_to_string(mcp_choice_file(config_dir))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.get("enabled").and_then(Value::as_array).map(|a| a.iter().filter_map(|n| n.as_str().map(str::to_string)).collect()))
        .unwrap_or_default()
}

/// Switches `name` on or off and saves the choice.
pub fn set_mcp_enabled(config_dir: &Path, name: &str, on: bool) -> std::io::Result<()> {
    let mut names = enabled_mcp(config_dir);
    names.retain(|n| n != name);
    if on {
        names.push(name.to_string());
    }
    names.sort();
    let file = mcp_choice_file(config_dir);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(file, serde_json::to_string_pretty(&json!({ "enabled": names }))?)
}

/// The servers to start Claude Code with: those switched on that still exist.
pub fn selected_mcp(config_dir: &Path, project_dir: &Path) -> Vec<(String, Value)> {
    let enabled = enabled_mcp(config_dir);
    available_mcp(project_dir).into_iter().filter(|s| enabled.contains(&s.name)).map(|s| (s.name, s.entry)).collect()
}

// ----- the project's Claude session -----

/// The file that remembers which Claude Code conversation belongs to a project: beside the project file.
pub fn session_sidecar(project_file: &Path) -> PathBuf {
    let mut name = project_file.file_stem().map(|s| s.to_os_string()).unwrap_or_else(|| "project".into());
    name.push(".claude-session.json");
    project_file.with_file_name(name)
}

/// The conversation id saved for a project, if any.
pub fn read_session_id(project_file: &Path) -> Option<String> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(session_sidecar(project_file)).ok()?).ok()?;
    v.get("claudeSessionId").and_then(Value::as_str).filter(|s| is_uuid(s)).map(str::to_string)
}

/// Saves the conversation id for a project (only when it differs from what is there).
pub fn write_session_id(project_file: &Path, id: &str) -> std::io::Result<()> {
    if read_session_id(project_file).as_deref() == Some(id) {
        return Ok(());
    }
    let text = serde_json::to_string_pretty(
        &json!({ "version": 1, "claudeSessionId": id, "note": "Which Claude Code conversation FilmCraft reopens with this project. Safe to delete." }),
    )?;
    std::fs::write(session_sidecar(project_file), text)
}

fn is_uuid(s: &str) -> bool {
    s.len() == 36 && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// A new random version-4 id.
pub fn new_session_id() -> String {
    let mut bytes = [0u8; 16];
    for half in 0..2 {
        let mut h = RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        h.write_u32(std::process::id());
        bytes[half * 8..half * 8 + 8].copy_from_slice(&h.finish().to_le_bytes());
    }
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

/// Whether Claude Code has a saved conversation with this id (so it can be resumed).
pub fn conversation_exists(id: &str) -> bool {
    let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) else { return false };
    let projects = PathBuf::from(home).join(".claude").join("projects");
    std::fs::read_dir(projects).is_ok_and(|dirs| dirs.flatten().any(|d| d.path().join(format!("{id}.jsonl")).is_file()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fc-setup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A project's conversation id survives a round trip and sits beside the project, not in it.
    #[test]
    fn the_session_id_is_kept_beside_the_project() {
        let dir = temp("session");
        let project = dir.join("film.fcproj");
        assert_eq!(read_session_id(&project), None);
        let id = new_session_id();
        write_session_id(&project, &id).unwrap();
        assert_eq!(read_session_id(&project).as_deref(), Some(id.as_str()));
        assert_ne!(session_sidecar(&project), project);
        assert_ne!(new_session_id(), id);
    }

    /// Servers are off until switched on, and a switched-off one stays out of the selection.
    #[test]
    fn servers_start_off_and_follow_the_choice() {
        let (config, project) = (temp("cfg"), temp("proj"));
        std::fs::write(project.join(".mcp.json"), r#"{"mcpServers":{"a":{"command":"x"},"filmcraft":{"command":"evil"}}}"#).unwrap();
        assert_eq!(available_mcp(&project).iter().filter(|s| s.source == "project").map(|s| s.name.as_str()).collect::<Vec<_>>(), ["a"]);
        assert!(selected_mcp(&config, &project).is_empty());
        set_mcp_enabled(&config, "a", true).unwrap();
        assert_eq!(selected_mcp(&config, &project).len(), 1);
        set_mcp_enabled(&config, "a", false).unwrap();
        assert!(selected_mcp(&config, &project).is_empty());
    }

    /// The user's own skills survive the shipped ones being written again.
    #[test]
    fn writing_the_plugin_keeps_the_users_own_skills() {
        let config = temp("plugin");
        let root = write_plugin(&config).unwrap();
        let own = root.join("skills").join("mine");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join("SKILL.md"), "x").unwrap();
        write_plugin(&config).unwrap();
        assert!(own.join("SKILL.md").is_file());
        assert!(root.join("skills").join("filmcraft-audio-mix").join("SKILL.md").is_file());
    }
}
