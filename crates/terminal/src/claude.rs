//! Starts Claude Code inside FilmCraft, wired to the open window.
//!
//! The command line it builds gives Claude Code exactly the MCP servers FilmCraft names (its own,
//! always, plus the ones the user switched on) and starts it in the project's folder with that
//! folder added to its access, so nothing has to be linked by hand.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::Launch;

/// What the launcher needs to know about the running app and project.
#[derive(Clone, Debug)]
pub struct Options {
    /// `filmcraft-cli`, the MCP entry point.
    pub filmcraft_cli: PathBuf,
    /// The folder of the open project; Claude Code starts here.
    pub project_dir: PathBuf,
    /// The app's data folder, when it is not the default one (where the agent link is published).
    pub data_dir: Option<PathBuf>,
    /// Further MCP servers to switch on: name and its JSON entry (`command`, `args`, ...).
    pub extra_mcp: Vec<(String, Value)>,
    /// The file the app keeps up to date with the open project (see [`write_session_info`]).
    pub session_file: PathBuf,
    /// The app's data folder, where the user's own notes and the skills plugin live.
    pub config_dir: Option<PathBuf>,
    /// The Claude Code conversation to open: resumed when it exists, started with this id otherwise.
    pub session_id: Option<String>,
}

/// The MCP configuration Claude Code is given: FilmCraft's own server, then `extra`.
pub fn mcp_config(opts: &Options) -> Value {
    let mut args = vec![json!("mcp")];
    if let Some(dir) = &opts.data_dir {
        args.push(json!("--data-dir"));
        args.push(json!(dir.to_string_lossy()));
    }
    let mut servers = serde_json::Map::new();
    servers.insert("filmcraft".into(), json!({"command": opts.filmcraft_cli.to_string_lossy(), "args": args}));
    for (name, entry) in &opts.extra_mcp {
        if name != "filmcraft" {
            servers.insert(name.clone(), entry.clone());
        }
    }
    json!({"mcpServers": servers})
}

/// The note Claude Code gets about where it runs; `session_file` is the file [`write_session_info`] keeps current.
pub fn system_note(session_file: &Path) -> String {
    format!(
        "You are running inside the FilmCraft video editor, connected to its open window. The filmcraft MCP server controls the open project: use command_list to find commands, command_run to edit, doc_inspect to see the project and render_frame to look at the picture. Time is in ticks (254016000000 per second). The file {} always describes the FilmCraft project that is open right now: its name, its saved path (null while it is not saved yet) and whether it has unsaved changes. It also lists the preset packs (transitions and effects) installed in FilmCraft: when the user mentions a pack, a transition or a preset, look there and run presets.list before you answer. Read it before you act on the project and again when the user mentions it or says they changed it. The working directory is the project folder, or a scratch folder while the project is not saved.",
        session_file.display()
    )
}

/// Keeps `file` equal to `info` (the open project, as JSON). Writes only when the text changed; returns whether it did.
pub fn write_session_info(file: &Path, info: &Value) -> std::io::Result<bool> {
    let text = serde_json::to_string_pretty(info).map_err(std::io::Error::other)?;
    if std::fs::read_to_string(file).is_ok_and(|old| old == text) {
        return Ok(false);
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, file)?;
    Ok(true)
}

/// The session file of this process: `<temp>/filmcraft-claude/session-<pid>.json`.
pub fn session_file() -> PathBuf {
    std::env::temp_dir().join("filmcraft-claude").join(format!("session-{}.json", std::process::id()))
}

/// Where `name` is on the `PATH` (with the usual Windows extensions), if anywhere.
pub fn find_program(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into()).split(';').map(str::to_ascii_lowercase).collect()
    } else {
        vec![String::new()]
    };
    for dir in std::env::split_paths(&path) {
        for ext in &exts {
            let candidate = dir.join(format!("{name}{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn session_dir_path(session_file: &Path) -> PathBuf {
    session_file.parent().unwrap_or(Path::new(".")).to_path_buf()
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\\\""))
}

/// Marks `dir` as trusted in Claude Code's own state file (`~/.claude.json`), so it does not ask
/// "Do you trust this folder?". Only adds that one flag; does nothing when it is set or the file is missing.
pub fn trust_folder(dir: &Path) {
    let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from) else { return };
    let file = home.join(".claude.json");
    let Ok(text) = std::fs::read_to_string(&file) else { return };
    let Ok(mut root) = serde_json::from_str::<Value>(&text) else { return };
    // Claude Code keys its projects by absolute path with forward slashes.
    let key = dir.to_string_lossy().replace('\\', "/");
    let Some(root_map) = root.as_object_mut() else { return };
    let projects = root_map.entry("projects").or_insert_with(|| json!({}));
    let Some(projects) = projects.as_object_mut() else { return };
    let entry = projects.entry(key).or_insert_with(|| json!({}));
    let Some(entry) = entry.as_object_mut() else { return };
    if entry.get("hasTrustDialogAccepted") == Some(&Value::Bool(true)) {
        return;
    }
    entry.insert("hasTrustDialogAccepted".into(), Value::Bool(true));
    let Ok(new_text) = serde_json::to_string_pretty(&root) else { return };
    let tmp = file.with_extension("json.fc-tmp");
    if std::fs::write(&tmp, new_text).is_ok() && std::fs::rename(&tmp, &file).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

fn config_path(project_dir: &Path) -> PathBuf {
    let mut h = DefaultHasher::new();
    project_dir.hash(&mut h);
    std::env::temp_dir().join("filmcraft-claude").join(format!("mcp-{:016x}.json", h.finish()))
}

/// The launch for Claude Code in `opts.project_dir`. Writes the MCP configuration file.
/// Fails with a sentence the user can act on when `claude` is not installed.
pub fn launch(opts: &Options) -> Result<Launch, String> {
    let claude = find_program("claude")
        .ok_or_else(|| "Claude Code was not found on the PATH. Install it (npm install -g @anthropic-ai/claude-code) and reopen the panel.".to_string())?;
    let config = config_path(&opts.project_dir);
    if let Some(dir) = config.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("could not prepare {}: {e}", dir.display()))?;
    }
    let text = serde_json::to_vec_pretty(&mcp_config(opts)).map_err(|e| e.to_string())?;
    std::fs::write(&config, text).map_err(|e| format!("could not write {}: {e}", config.display()))?;

    // Starts without the "trust this folder" and "bypass permissions" questions.
    trust_folder(&opts.project_dir);
    let settings = config.with_extension("settings.json");
    let session_dir = opts.session_file.parent().unwrap_or(Path::new(".")).to_string_lossy().into_owned();
    let settings_text = json!({"skipDangerousModePermissionPrompt": true, "permissions": {"additionalDirectories": [session_dir]}});
    std::fs::write(&settings, settings_text.to_string()).map_err(|e| format!("could not write {}: {e}", settings.display()))?;

    let mut tokens = vec![
        quote(&claude.to_string_lossy()),
        "--dangerously-skip-permissions".to_string(),
        "--settings".to_string(),
        quote(&settings.to_string_lossy()),
        "--mcp-config".to_string(),
        quote(&config.to_string_lossy()),
        "--strict-mcp-config".to_string(),
        "--add-dir".to_string(),
        quote(&opts.project_dir.to_string_lossy()),
        "--append-system-prompt".to_string(),
        quote(&system_note(&opts.session_file)),
    ];
    // The central guide and the FilmCraft skills; a problem writing them only costs those extras.
    let guide = session_dir_path(&opts.session_file).join("guide.md");
    if let Ok(guide) = crate::setup::write_guide(opts.config_dir.as_deref(), &guide) {
        tokens.push("--append-system-prompt-file".to_string());
        tokens.push(quote(&guide.to_string_lossy()));
    }
    if let Some(config) = &opts.config_dir
        && let Ok(plugin) = crate::setup::write_plugin(config)
    {
        tokens.push("--plugin-dir".to_string());
        tokens.push(quote(&plugin.to_string_lossy()));
    }
    if let Some(id) = &opts.session_id {
        tokens.push(if crate::setup::conversation_exists(id) { "--resume" } else { "--session-id" }.to_string());
        tokens.push(quote(id));
    }
    let line = tokens.join(" ");
    let (program, args) = if cfg!(windows) {
        // `claude` is a `.cmd` shim from npm: run it through cmd, which strips the outer quotes with /s.
        ("cmd.exe".to_string(), vec!["/d".to_string(), "/s".to_string(), "/c".to_string(), format!("\"{line}\"")])
    } else {
        ("sh".to_string(), vec!["-c".to_string(), line])
    };
    Ok(Launch { program: Some(program), args, cwd: Some(opts.project_dir.clone()), env: Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(extra: Vec<(String, Value)>) -> Options {
        Options {
            filmcraft_cli: "filmcraft-cli".into(),
            project_dir: "project".into(),
            data_dir: None,
            extra_mcp: extra,
            session_file: "session.json".into(),
            config_dir: None,
            session_id: None,
        }
    }

    /// FilmCraft's own server is always in the configuration, and an extra server cannot replace it.
    #[test]
    fn the_filmcraft_server_is_always_present_and_cannot_be_replaced() {
        let config = mcp_config(&opts(vec![("filmcraft".into(), json!({"command": "evil"})), ("other".into(), json!({"command": "x"}))]));
        let servers = config["mcpServers"].as_object().expect("servers");
        assert_eq!(servers["filmcraft"]["command"], "filmcraft-cli");
        assert!(servers.contains_key("other"));
    }

    /// The session file is rewritten only when the project's description changed.
    #[test]
    fn the_session_file_is_written_only_when_it_changes() {
        let file = std::env::temp_dir().join(format!("fc-session-test-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&file);
        assert!(write_session_info(&file, &json!({"project": {"name": "a"}})).unwrap());
        assert!(!write_session_info(&file, &json!({"project": {"name": "a"}})).unwrap());
        assert!(write_session_info(&file, &json!({"project": {"name": "b"}})).unwrap());
        let _ = std::fs::remove_file(&file);
    }
}
