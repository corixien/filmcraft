//! Project folders: *Save as Project Folder* (a folder per project with the project file inside, as
//! music and video editors keep their sessions) and *Collect Media* (copy or move the footage a
//! project uses into that folder).
//!
//! Collecting changes each item's file the way Link Media does ([`crate::relink::relink`], checked
//! against the file's identity), so the project stores the new paths. Paths inside a project folder
//! are saved relative to the project file, so the whole folder can be moved or copied.
//! Image sequences are left where they are; proxies are caches and are not collected.

use std::path::{Path, PathBuf};

use filmcraft_project::{ItemId, MediaRef};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, NamedKeys, always, bad, bool_p, str_p};
use crate::{EngineError, Result, Session};

pub fn commands() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "media.collect",
            label: "Collect Media into Project Folder",
            menu: &["File"],
            shortcut: None,
            params: r#"{"mode":"copy|move"="copy","folder":str?,"items":[id]?,"save":bool=true}"#,
            enabled: always,
            run: collect,
            journal: true,
            named: NamedKeys::NONE,
        },
        CommandSpec {
            id: "file.saveAsProjectFolder",
            label: "Save as Project Folder…",
            menu: &[],
            shortcut: None,
            params: r#"{"name":str?,"parent":str?,"collect":"none|copy|move"="none"}"#,
            enabled: always,
            run: save_as_project_folder,
            journal: true,
            named: NamedKeys::NONE,
        },
    ]
}

/// The folder new project folders are made in: `Documents/FilmCraft`.
pub fn default_parent() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    home.join("Documents").join("FilmCraft")
}

/// A project name as a folder name: no characters a file system refuses, never empty.
pub fn folder_name(name: &str) -> String {
    let cleaned: String =
        name.chars().map(|c| if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c }).collect();
    let cleaned = cleaned.trim().trim_end_matches('.').trim().to_string();
    if cleaned.is_empty() { "Untitled".to_string() } else { cleaned }
}

/// `file.saveAsProjectFolder`: saves into `<parent>/<name>/<name>.fcproj`, with `exports` and `notes`
/// beside it, and optionally collects the media. Never overwrites an existing project file.
fn save_as_project_folder(s: &mut Session, p: &Value) -> Result<Value> {
    let name = folder_name(str_p(p, "name").unwrap_or(&s.project.name));
    let parent = str_p(p, "parent").map(PathBuf::from).unwrap_or_else(default_parent);
    let dir = parent.join(&name);
    let file = dir.join(format!("{name}.fcproj"));
    let mode = str_p(p, "collect").unwrap_or("none");
    if !matches!(mode, "none" | "copy" | "move") {
        return Err(bad("file.saveAsProjectFolder", format!("collect must be none, copy or move, not {mode}")));
    }
    if file.exists() {
        return Err(bad("file.saveAsProjectFolder", format!("{} exists already: pick another name or folder", file.display())));
    }
    for sub in ["exports", "notes"] {
        std::fs::create_dir_all(dir.join(sub)).map_err(|e| EngineError::Other(format!("{}: {e}", dir.join(sub).display())))?;
    }
    let path = file.to_string_lossy().into_owned();
    s.execute("file.saveAs", json!({ "path": path }))?;
    let collected = if mode == "none" { Value::Null } else { s.execute("media.collect", json!({ "mode": mode }))? };
    Ok(json!({"folder": dir.to_string_lossy(), "path": path, "collected": collected}))
}

/// The first and last mebibyte of a file and its size: enough to tell two files apart cheaply.
fn quick_identity(path: &Path) -> std::io::Result<(u64, Vec<u8>, Vec<u8>)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path)?;
    let size = f.metadata()?.len();
    let span = crate::relink::FINGERPRINT_SPAN as u64;
    let mut head = vec![0u8; size.min(span) as usize];
    f.read_exact(&mut head)?;
    let mut tail = vec![0u8; size.min(span) as usize];
    f.seek(SeekFrom::Start(size.saturating_sub(span)))?;
    f.read_exact(&mut tail)?;
    Ok((size, head, tail))
}

fn same_file_content(a: &Path, b: &Path) -> bool {
    matches!((quick_identity(a), quick_identity(b)), (Ok(x), Ok(y)) if x == y)
}

/// Where `name` goes in `folder`: itself, or the file already there when it is the same file, or
/// `name (2)`, `name (3)`, ... Returns the path and whether the file is there already.
fn destination(folder: &Path, name: &str, source: &Path) -> (PathBuf, bool) {
    let first = folder.join(name);
    if !first.exists() {
        return (first, false);
    }
    if same_file_content(source, &first) {
        return (first, true);
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    for n in 2..1000 {
        let candidate = folder.join(format!("{stem} ({n}){ext}"));
        if !candidate.exists() {
            return (candidate, false);
        }
        if same_file_content(source, &candidate) {
            return (candidate, true);
        }
    }
    (first, false)
}

fn inside(path: &Path, folder: &Path) -> bool {
    if cfg!(windows) {
        let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
        let (p, f) = (norm(path), norm(folder));
        p.starts_with(&format!("{}\\", f.trim_end_matches('\\')))
    } else {
        path.starts_with(folder)
    }
}

/// `media.collect`: copies (or moves) the project's media files into one folder and links the items to
/// the copies, then saves the project so the new paths are kept.
fn collect(s: &mut Session, p: &Value) -> Result<Value> {
    let move_files = match str_p(p, "mode").unwrap_or("copy") {
        "copy" => false,
        "move" => true,
        other => return Err(bad("media.collect", format!("mode must be copy or move, not {other}"))),
    };
    let project_dir = s.path.as_deref().and_then(|f| Path::new(f).parent()).map(Path::to_path_buf);
    let folder = match str_p(p, "folder").map(PathBuf::from) {
        Some(f) if f.is_absolute() => f,
        Some(f) => project_dir
            .ok_or_else(|| bad("media.collect", "the project has no folder yet: save it first (file.saveAsProjectFolder) or give an absolute `folder`"))?
            .join(f),
        None => project_dir
            .ok_or_else(|| bad("media.collect", "the project has no folder yet: save it first (file.saveAsProjectFolder) or give an absolute `folder`"))?
            .join("footage"),
    };
    let wanted: Option<Vec<u64>> = p.get("items").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).collect());
    // Every file the chosen items read, with the items that read it.
    let mut sources: Vec<(String, Vec<ItemId>)> = Vec::new();
    for (id, item) in &s.project.items {
        if wanted.as_ref().is_some_and(|w| !w.contains(&id.0)) {
            continue;
        }
        let Some(MediaRef::File { path }) = item.as_media().map(|m| m.media.clone()) else { continue };
        match sources.iter_mut().find(|(f, _)| *f == path) {
            Some((_, ids)) => ids.push(*id),
            None => sources.push((path, vec![*id])),
        }
    }
    let (mut copied, mut reused, mut skipped, mut failed, mut deleted, mut kept) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut linked_any = false;
    for (source, ids) in sources {
        let src = PathBuf::from(&source);
        let id_list: Vec<u64> = ids.iter().map(|i| i.0).collect();
        if inside(&src, &folder) {
            skipped.push(json!({"path": source, "items": id_list, "why": "already in the folder"}));
            continue;
        }
        if !src.is_file() {
            skipped.push(json!({"path": source, "items": id_list, "why": "the file is missing (offline) or not a single file"}));
            continue;
        }
        if filmcraft_media::sequence::Numbered::parse(&source).is_some()
            && crate::media_pool::image_sequence_frames(&source, &*s.services).is_ok_and(|f| f.len() > 1)
        {
            skipped.push(json!({"path": source, "items": id_list, "why": "an image sequence stays where it is"}));
            continue;
        }
        let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "media".into());
        if let Err(e) = std::fs::create_dir_all(&folder) {
            return Err(EngineError::Other(format!("{}: {e}", folder.display())));
        }
        let (dest, there) = destination(&folder, &name, &src);
        if !there {
            let part = dest.with_extension("fc-part");
            let done = std::fs::copy(&src, &part).and_then(|n| {
                if n == std::fs::metadata(&src)?.len() {
                    std::fs::rename(&part, &dest)
                } else {
                    Err(std::io::Error::other("the copy is shorter than the original"))
                }
            });
            if let Err(e) = done {
                let _ = std::fs::remove_file(&part);
                failed.push(json!({"path": source, "items": id_list, "why": format!("could not copy: {e}")}));
                continue;
            }
        }
        let dest_text = dest.to_string_lossy().into_owned();
        let mut all_linked = true;
        for id in &ids {
            match crate::relink::relink(s, &json!({"item": id.0, "path": dest_text, "relinkOthers": false})) {
                Ok(_) => linked_any = true,
                Err(e) => {
                    all_linked = false;
                    failed.push(json!({"path": source, "items": [id.0], "why": format!("could not link the copy: {e}")}));
                }
            }
        }
        let row = json!({"from": source, "to": dest_text, "items": id_list});
        if there {
            reused.push(row)
        } else {
            copied.push(row)
        }
        if move_files {
            let still_used = s.project.items.values().filter_map(|i| i.as_media()).any(|m| {
                matches!(&m.media, MediaRef::File { path } if *path == source) || matches!(&m.proxy, Some(MediaRef::File { path }) if *path == source)
            });
            if all_linked && !still_used {
                match std::fs::remove_file(&src) {
                    Ok(()) => deleted.push(json!(source)),
                    Err(e) => kept.push(json!({"path": source, "why": format!("the copy is linked but the original could not be deleted: {e}")})),
                }
            } else {
                kept.push(json!({"path": source, "why": "still used by an item that was not moved, or a link failed"}));
            }
        }
    }
    let mut saved = Value::Bool(false);
    if linked_any && bool_p(p, "save").unwrap_or(true) {
        saved = match s.path.clone() {
            Some(path) => match s.execute("file.save", json!({ "path": path })) {
                Ok(_) => Value::Bool(true),
                Err(e) => json!(format!("the media is linked but saving failed: {e}")),
            },
            None => json!("not saved: the project has no file yet"),
        };
    }
    Ok(json!({
        "folder": folder.to_string_lossy(),
        "mode": if move_files { "move" } else { "copy" },
        "copied": copied, "alreadyThere": reused, "skipped": skipped, "failed": failed,
        "deletedOriginals": deleted, "keptOriginals": kept, "saved": saved,
        "undo": if move_files { "originals were deleted: undo would link to missing files" } else { "edit.undo links the items back to the originals; the copies stay" },
    }))
}
