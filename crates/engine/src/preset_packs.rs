//! Preset packs (Premiere transition and effect preset packs, `.prfpset`): installing, listing, removing
//! and updating them, and applying their presets at a cut.
//!
//! A pack is one folder in the preset library (`<data dir>/Effect Presets/<pack>/…`), so the library scan
//! that already loads `.prfpset` files loads the pack, and removing the folder removes the pack. A pack
//! comes from a file, a folder, a ZIP archive or an `https` address. Only preset files (`.prfpset`,
//! `.json`) are taken from it; archive entries that try to leave the pack folder are refused.
//!
//! Applying works like Premiere: a preset on a clip (`presets.apply`), or on the clips at a cut
//! (`presets.applyAtCut`: the outgoing clip gets its "out" preset, the incoming one its "in" preset), or
//! on an adjustment layer laid over the cut.

use std::path::{Path, PathBuf};

use filmcraft_project::{ClipId, TrackKind};
use filmcraft_time::Tick;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, NamedKeys, always, bad, bool_p, has_seq, str_p, time_p, track_p};
use crate::{EngineError, Result, Session};

/// Most bytes of an archive or preset file taken in.
const MAX_ARCHIVE: u64 = 1 << 30;
/// Most preset files in one pack.
const MAX_FILES: usize = 20_000;

pub fn commands() -> Vec<CommandSpec> {
    let spec =
        |id, label, params, enabled, run, journal| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled, run, journal, named: NamedKeys::NONE };
    vec![
        spec("presets.packs", "List Preset Packs", "{}", always, packs, false),
        spec("presets.installPack", "Install Preset Pack", r#"{"path":str?,"url":str?,"name":str?,"replace":bool=false}"#, always, install_pack, true),
        spec("presets.removePack", "Remove Preset Pack", r#"{"name":str}"#, always, remove_pack, true),
        spec(
            "presets.applyAtCut",
            "Apply Preset at Cut",
            r#"{"preset":str?,"outPreset":str?,"inPreset":str?,"time":ticks?,"seconds":f64?,"frame":n?,"timecode":str?,"track":id|name?,"adjustment":bool=false,"adjustmentSeconds":f64=1}"#,
            has_seq,
            apply_at_cut,
            true,
        ),
    ]
}

fn library_dir(s: &Session, cmd: &str) -> Result<PathBuf> {
    s.presets.library_dir().ok_or_else(|| bad(cmd, "this session has no data folder, so there is no preset library"))
}

fn is_preset_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    (lower.ends_with(".prfpset") || lower.ends_with(".json")) && !lower.contains("__macosx")
}

/// The folder a pack lives in, if `name` names one (never a path).
fn pack_dir(lib: &Path, name: &str, cmd: &str) -> Result<PathBuf> {
    let clean = crate::collect::folder_name(name);
    if clean != name.trim() || clean.starts_with('.') {
        return Err(bad(cmd, format!("`{name}` is not a pack name")));
    }
    Ok(lib.join(clean))
}

/// `presets.packs`: the packs in the library with their presets.
fn packs(s: &mut Session, _: &Value) -> Result<Value> {
    let lib = library_dir(s, "presets.packs")?;
    let entries = s.presets.library_entries();
    let mut out = Vec::new();
    let mut children: Vec<_> = std::fs::read_dir(&lib).map(|rd| rd.flatten().collect()).unwrap_or_default();
    children.sort_by_key(|e| e.file_name());
    for entry in children {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
        if !is_dir && !is_preset_name(&name) {
            continue;
        }
        let mut files = 0usize;
        let mut presets: Vec<&str> = Vec::new();
        for (file, names) in &entries {
            if Path::new(file).starts_with(&path) {
                files += 1;
                presets.extend(names.iter().map(String::as_str));
            }
        }
        out.push(json!({"name": name, "path": path.to_string_lossy(), "folder": is_dir, "files": files, "presetCount": presets.len(), "presets": presets}));
    }
    Ok(json!({"folder": lib.to_string_lossy(), "packs": out}))
}

/// Copies the preset files below `from` into `to`, keeping their folders. Returns how many.
fn copy_tree(from: &Path, to: &Path, depth: usize, count: &mut usize) -> std::io::Result<()> {
    if depth > 8 {
        return Ok(());
    }
    for entry in std::fs::read_dir(from)?.flatten() {
        let kind = entry.file_type()?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if kind.is_symlink() || name.starts_with('.') {
            continue;
        }
        if kind.is_dir() {
            copy_tree(&entry.path(), &to.join(&name), depth + 1, count)?;
        } else if kind.is_file() && is_preset_name(&name) {
            if *count >= MAX_FILES {
                return Err(std::io::Error::other("too many preset files in the pack"));
            }
            std::fs::create_dir_all(to)?;
            std::fs::copy(entry.path(), to.join(&name))?;
            *count += 1;
        }
    }
    Ok(())
}

/// Extracts the preset files of a ZIP archive into `to`. Returns how many.
fn unzip_presets(bytes: &[u8], to: &Path) -> Result<usize> {
    let limits = craft_zip::Limits { max_entries: MAX_FILES as u64 * 4, max_total_bytes: MAX_ARCHIVE };
    let mut archive = craft_zip::Archive::open(bytes, limits).map_err(|e| EngineError::Other(format!("not a readable ZIP archive: {e}")))?;
    let mut count = 0usize;
    for index in 0..archive.len() {
        let Ok(Some(name)) = archive.entry_name(index) else { continue };
        if archive.entry_is_dir(index).ok().flatten().unwrap_or(false) || archive.entry_is_symlink(index).ok().flatten().unwrap_or(false) {
            continue;
        }
        let Some(rel) = craft_zip::sanitize_path(&name) else {
            return Err(EngineError::Other(format!("the archive has an entry that leaves the pack folder: {name}")));
        };
        if !is_preset_name(rel) {
            continue;
        }
        if count >= MAX_FILES {
            return Err(EngineError::Other("too many preset files in the archive".into()));
        }
        let data = archive
            .read_index(index, 256 * 1024 * 1024)
            .map_err(|e| EngineError::Other(format!("{name}: {e}")))?
            .ok_or_else(|| EngineError::Other(format!("{name}: cannot be read")))?;
        let target = rel.split(['/', '\\']).filter(|c| !c.is_empty()).fold(to.to_path_buf(), |p, c| p.join(c));
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir).map_err(|e| EngineError::Other(format!("{}: {e}", dir.display())))?;
        }
        std::fs::write(&target, data).map_err(|e| EngineError::Other(format!("{}: {e}", target.display())))?;
        count += 1;
    }
    Ok(count)
}

/// Downloads an `https` address to a file in the temp folder with the system's `curl`.
fn download(url: &str) -> Result<PathBuf> {
    if !url.to_ascii_lowercase().starts_with("https://") {
        return Err(bad("presets.installPack", "only https addresses can be downloaded"));
    }
    let leaf = url.split(['?', '#']).next().unwrap_or(url).rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or("pack.zip");
    let dir = std::env::temp_dir().join(format!("filmcraft-pack-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| EngineError::Other(format!("{}: {e}", dir.display())))?;
    let file = dir.join(crate::collect::folder_name(leaf));
    let out = std::process::Command::new("curl")
        .args([
            "--fail",
            "--location",
            "--silent",
            "--show-error",
            "--proto",
            "=https",
            "--max-filesize",
            &MAX_ARCHIVE.to_string(),
            "--max-time",
            "600",
            "--output",
        ])
        .arg(&file)
        .arg(url)
        .output()
        .map_err(|e| EngineError::Other(format!("could not start curl to download the pack: {e}")))?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&file);
        return Err(EngineError::Other(format!("download failed: {}", String::from_utf8_lossy(&out.stderr).trim())));
    }
    Ok(file)
}

/// `presets.installPack`: puts a pack into the library (a file, a folder, a ZIP archive or an `https` address).
fn install_pack(s: &mut Session, p: &Value) -> Result<Value> {
    let lib = library_dir(s, "presets.installPack")?;
    let replace = bool_p(p, "replace").unwrap_or(false);
    let (source, downloaded) = match (str_p(p, "path"), str_p(p, "url")) {
        (Some(path), None) => (PathBuf::from(path), false),
        (None, Some(url)) => (download(url)?, true),
        _ => return Err(bad("presets.installPack", "give either `path` or `url`")),
    };
    let result = install_from(s, &lib, &source, str_p(p, "name"), replace);
    if downloaded && let Some(dir) = source.parent() {
        let _ = std::fs::remove_dir_all(dir);
    }
    result
}

fn install_from(s: &mut Session, lib: &Path, source: &Path, name: Option<&str>, replace: bool) -> Result<Value> {
    let meta = std::fs::metadata(source).map_err(|e| bad("presets.installPack", format!("{}: {e}", source.display())))?;
    let stem = source.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Pack".into());
    let name = crate::collect::folder_name(name.unwrap_or(&stem));
    let target = pack_dir(lib, &name, "presets.installPack")?;
    if target.exists() && !replace {
        return Err(bad("presets.installPack", format!("a pack named `{name}` is installed already: pass `replace: true` to update it, or another `name`")));
    }
    // Built beside the library first, so a bad archive never costs the pack that is installed.
    let staging = lib.join(format!(".staging-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| EngineError::Other(format!("{}: {e}", staging.display())))?;
    let built = (|| -> Result<usize> {
        if meta.is_dir() {
            let mut count = 0;
            copy_tree(source, &staging, 0, &mut count).map_err(|e| EngineError::Other(format!("{}: {e}", source.display())))?;
            Ok(count)
        } else if meta.len() > MAX_ARCHIVE {
            Err(bad("presets.installPack", "the file is too large for a preset pack"))
        } else {
            let bytes = std::fs::read(source).map_err(|e| EngineError::Other(format!("{}: {e}", source.display())))?;
            if bytes.starts_with(b"PK") {
                unzip_presets(&bytes, &staging)
            } else if is_preset_name(&source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
                || crate::presets::is_preset_file(source, &bytes)
            {
                let file = source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "preset.prfpset".into());
                std::fs::write(staging.join(file), bytes).map_err(|e| EngineError::Other(e.to_string()))?;
                Ok(1)
            } else {
                Err(bad("presets.installPack", "that is not a preset file, a folder or a ZIP archive"))
            }
        }
    })();
    let count = match built {
        Ok(0) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(bad("presets.installPack", "no .prfpset or .json preset files were found there"));
        }
        Ok(n) => n,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(e);
        }
    };
    if target.exists() {
        std::fs::remove_dir_all(&target).map_err(|e| EngineError::Other(format!("could not replace {}: {e}", target.display())))?;
    }
    std::fs::rename(&staging, &target).map_err(|e| EngineError::Other(format!("{}: {e}", target.display())))?;
    let report = s.presets.rescan();
    let names: Vec<String> = s.presets.library_entries().into_iter().filter(|(f, _)| Path::new(f).starts_with(&target)).flat_map(|(_, n)| n).collect();
    Ok(json!({"pack": name, "folder": target.to_string_lossy(), "files": count, "presets": names, "scan": report.json(), "replaced": replace}))
}

/// `presets.removePack`: deletes a pack folder from the library; its presets go with it.
fn remove_pack(s: &mut Session, p: &Value) -> Result<Value> {
    let lib = library_dir(s, "presets.removePack")?;
    let name = str_p(p, "name").ok_or_else(|| bad("presets.removePack", "need `name`"))?;
    let target = pack_dir(&lib, name, "presets.removePack")?;
    if !target.exists() {
        return Err(bad("presets.removePack", format!("no pack named `{name}`: presets.packs lists them")));
    }
    let removed = if target.is_dir() { std::fs::remove_dir_all(&target) } else { std::fs::remove_file(&target) };
    removed.map_err(|e| EngineError::Other(format!("{}: {e}", target.display())))?;
    let report = s.presets.rescan();
    Ok(json!({"removed": name, "scan": report.json()}))
}

/// Where a preset pack wants its adjustment layer, from the preset's name: frames before the cut,
/// and frames after it when the name gives them ("Start 4 Frames Before Cut", "1 Frame Before 1
/// Frame After").
fn cut_timing(name: &str) -> Option<(u32, Option<u32>)> {
    let lower = name.to_ascii_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let count = |word: &str| words.windows(3).find(|w| w[1].starts_with("frame") && w[2] == word).and_then(|w| w[0].parse::<u32>().ok()).filter(|n| *n <= 1000);
    let before = count("before")?;
    Some((before, count("after")))
}

/// The frame just past a preset's last keyframe, at the sequence's rate (0 without keyframes).
fn keyframe_frames(s: &Session, name: &str) -> u32 {
    let Some(preset) = s.presets.find(name) else { return 0 };
    let last = preset.effects.iter().flat_map(|e| e.params.values()).flat_map(|p| p.keyframes.iter().map(|k| k.time.0)).max().unwrap_or(0);
    let frame = s.sequence_rate().tick_of(1).0.max(1);
    u32::try_from(last.max(0).saturating_add(frame - 1) / frame + 1).unwrap_or(0).min(10_000)
}

/// `presets.applyAtCut`: applies presets to the clips meeting at a cut (the playhead by default), or to an
/// adjustment layer laid over it.
fn apply_at_cut(s: &mut Session, p: &Value) -> Result<Value> {
    let both = str_p(p, "preset");
    let (out_name, in_name) = (str_p(p, "outPreset").or(both), str_p(p, "inPreset").or(both));
    if out_name.is_none() && in_name.is_none() {
        return Err(bad("presets.applyAtCut", "give `preset`, or `outPreset` and/or `inPreset`"));
    }
    let at = time_p(s, p, "").unwrap_or_else(|| s.playhead());
    let tolerance = s.sequence_rate().tick_of(1) / 2;
    let only = track_p(s, p, "track", "presets.applyAtCut")?;
    let near = |a: Tick, b: Tick| (a - b).abs() <= tolerance;
    let (mut outgoing, mut incoming): (Vec<ClipId>, Vec<ClipId>) = (Vec::new(), Vec::new());
    {
        let seq = s.active_sequence().ok_or(EngineError::NoSequence)?;
        for track in seq.all_tracks().filter(|t| t.kind == TrackKind::Video && only.is_none_or(|id| id == t.id)) {
            outgoing.extend(track.items.iter().filter(|i| near(i.end(), at)).map(|i| i.id));
            incoming.extend(track.items.iter().filter(|i| near(i.start, at)).map(|i| i.id));
        }
    }
    if outgoing.is_empty() && incoming.is_empty() {
        return Err(bad("presets.applyAtCut", "no clip starts or ends there: give `seconds`, `frame` or `timecode` of the cut, or move the playhead to it"));
    }
    // A preset named for adjustment-layer timing ("Start 4 Frames Before Cut") goes on a layer
    // placed that way, unless the caller says otherwise.
    let timing = both.and_then(cut_timing);
    if bool_p(p, "adjustment").unwrap_or(timing.is_some()) {
        let name = both.ok_or_else(|| bad("presets.applyAtCut", "an adjustment layer takes one `preset`"))?;
        let asked = p.get("adjustmentSeconds").and_then(Value::as_f64).filter(|v| *v > 0.0);
        let (length, start) = match timing {
            Some((before, after)) => {
                let rate = s.sequence_rate();
                let frames = after.map(|a| before + a).unwrap_or_else(|| (before * 2).max(keyframe_frames(s, name)));
                (asked.map(Tick::from_seconds_f64).unwrap_or_else(|| rate.tick_of(i64::from(frames))), at - rate.tick_of(i64::from(before)))
            }
            None => {
                let length = Tick::from_seconds_f64(asked.unwrap_or(1.0));
                (length, at - length / 2)
            }
        };
        let (seconds, start) = (length.seconds(), start.max(Tick::ZERO));
        let item = s.execute("file.newAdjustmentLayer", json!({ "seconds": seconds }))?["item"]
            .as_u64()
            .ok_or_else(|| EngineError::Other("no adjustment layer was made".into()))?;
        let placed = s.execute("timeline.place", json!({"item": item, "time": start.0, "track": "new", "audio": false}))?;
        let clips: Vec<u64> = placed["clips"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
        s.execute("presets.apply", json!({"preset": name, "clips": clips}))?;
        return Ok(json!({"cut": at.0, "adjustmentLayer": clips, "preset": name}));
    }
    let mut applied = Vec::new();
    for (name, clips) in [(out_name, &outgoing), (in_name, &incoming)] {
        if let Some(name) = name
            && !clips.is_empty()
        {
            let ids: Vec<u64> = clips.iter().map(|c| c.0).collect();
            s.execute("presets.apply", json!({"preset": name, "clips": ids}))?;
            applied.push(json!({"preset": name, "clips": ids}));
        }
    }
    if applied.is_empty() {
        return Err(bad("presets.applyAtCut", "there is no clip at the cut for the preset you named (outgoing and incoming differ)"));
    }
    Ok(json!({"cut": at.0, "applied": applied}))
}
