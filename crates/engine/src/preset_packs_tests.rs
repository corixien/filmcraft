//! Preset packs: installing from a folder, a ZIP archive and a file, refusing a second install without
//! `replace`, removing, and applying presets at a cut.

use filmcraft_project::ClipId;
use serde_json::json;

use crate::Session;
use crate::media_test_util::tmp_dir;
use crate::presets_tests::SAMPLE_PRFPSET_XML;

fn demo_with_library(root: &std::path::Path) -> Session {
    let mut s = Session::default();
    s.presets.set_dir(&root.join("data"));
    s.execute("file.openDemoProject", json!({})).unwrap();
    s
}

fn has_preset(s: &mut Session, name: &str) -> bool {
    s.execute("presets.list", json!({})).unwrap().to_string().contains(name)
}

#[test]
fn a_pack_installs_from_a_folder_updates_only_when_asked_and_leaves_with_its_folder() {
    let root = tmp_dir("pack-folder");
    let mut s = demo_with_library(&root);
    let src = root.join("My Pack Download");
    std::fs::create_dir_all(src.join("Sub")).unwrap();
    std::fs::write(src.join("Sub").join("bw.prfpset"), SAMPLE_PRFPSET_XML).unwrap();
    std::fs::write(src.join("readme.txt"), "not a preset").unwrap();

    let r = s.execute("presets.installPack", json!({"path": src.to_string_lossy(), "name": "Seamless"})).unwrap();
    assert_eq!(r["files"], 1, "{r}");
    assert!(has_preset(&mut s, "Sample Black and White"));
    let packs = s.execute("presets.packs", json!({})).unwrap();
    assert_eq!(packs["packs"][0]["name"], "Seamless");
    assert_eq!(packs["packs"][0]["presetCount"], 1, "{packs}");
    assert!(!root.join("data").join("Effect Presets").join("Seamless").join("readme.txt").exists(), "only preset files are taken");

    assert!(s.execute("presets.installPack", json!({"path": src.to_string_lossy(), "name": "Seamless"})).is_err());
    s.execute("presets.installPack", json!({"path": src.to_string_lossy(), "name": "Seamless", "replace": true})).unwrap();
    assert!(s.execute("presets.removePack", json!({"name": "../data"})).is_err(), "a pack name is never a path");
    s.execute("presets.removePack", json!({"name": "Seamless"})).unwrap();
    assert!(!has_preset(&mut s, "Sample Black and White"));
    assert!(s.execute("presets.installPack", json!({"path": root.join("empty").to_string_lossy()})).is_err());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_zip_archive_installs_taking_only_its_preset_files() {
    let root = tmp_dir("pack-zip");
    let mut s = demo_with_library(&root);
    let mut w = craft_zip::Writer::new();
    w.add("Pack/Transitions/bw.prfpset", SAMPLE_PRFPSET_XML.as_bytes(), craft_zip::Compression::Deflated).unwrap();
    w.add("Pack/preview.mp4", b"video", craft_zip::Compression::Stored).unwrap();
    let zip = root.join("Pack.zip");
    std::fs::write(&zip, w.finish().unwrap()).unwrap();
    let r = s.execute("presets.installPack", json!({"path": zip.to_string_lossy()})).unwrap();
    assert_eq!(r["pack"], "Pack");
    assert_eq!(r["files"], 1);
    assert!(has_preset(&mut s, "Sample Black and White"));
    assert!(!root.join("data").join("Effect Presets").join("Pack").join("Pack").join("preview.mp4").exists());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_preset_is_applied_to_the_clips_that_meet_at_a_cut() {
    let root = tmp_dir("pack-cut");
    let mut s = demo_with_library(&root);
    let file = root.join("bw.prfpset");
    std::fs::write(&file, SAMPLE_PRFPSET_XML).unwrap();
    s.execute("presets.installPack", json!({"path": file.to_string_lossy()})).unwrap();

    let (a, b, cut) = {
        let t = &s.active_sequence().unwrap().video_tracks[0];
        let a = t.items.iter().find(|i| t.items.iter().any(|j| j.start == i.end())).expect("two clips meet in the demo project");
        let b = t.items.iter().find(|j| j.start == a.end()).unwrap();
        (a.id, b.id, a.end())
    };
    let has_fx = |s: &Session, c: ClipId| s.active_sequence().unwrap().find_item(c).unwrap().1.effect("black_white").is_some();
    s.execute("presets.applyAtCut", json!({"outPreset": "Sample Black and White", "time": cut.0})).unwrap();
    assert!(has_fx(&s, a) && !has_fx(&s, b), "the outgoing clip only");
    s.execute("presets.applyAtCut", json!({"inPreset": "Sample Black and White", "time": cut.0})).unwrap();
    assert!(has_fx(&s, b));
    assert!(s.execute("presets.applyAtCut", json!({"preset": "Sample Black and White", "seconds": 0.123456})).is_err(), "no cut there");
    assert!(s.execute("presets.applyAtCut", json!({})).is_err());
    // an adjustment layer over the cut carries the preset
    let r = s.execute("presets.applyAtCut", json!({"preset": "Sample Black and White", "time": cut.0, "adjustment": true, "adjustmentSeconds": 0.5})).unwrap();
    let layer = ClipId(r["adjustmentLayer"][0].as_u64().expect("the layer was placed"));
    assert!(has_fx(&s, layer));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_preset_timed_by_its_name_goes_on_an_adjustment_layer_around_the_cut() {
    let root = tmp_dir("pack-timed");
    let mut s = demo_with_library(&root);
    let file = root.join("timed.prfpset");
    let name = "Sample (Start 4 Frames Before Cut)";
    std::fs::write(&file, SAMPLE_PRFPSET_XML.replace("Sample Black and White", name)).unwrap();
    s.execute("presets.installPack", json!({"path": file.to_string_lossy()})).unwrap();
    let cut = {
        let t = &s.active_sequence().unwrap().video_tracks[0];
        t.items.iter().find(|i| t.items.iter().any(|j| j.start == i.end())).unwrap().end()
    };
    let r = s.execute("presets.applyAtCut", json!({"preset": name, "time": cut.0})).unwrap();
    let layer = ClipId(r["adjustmentLayer"][0].as_u64().expect("an adjustment layer"));
    let (start, end) = {
        let item = s.active_sequence().unwrap().find_item(layer).unwrap().1;
        (item.start, item.end())
    };
    let frame = s.sequence_rate().tick_of(1);
    assert!(start < cut && end > cut);
    assert_eq!((cut - start).0 / frame.0, 4);
    // asking for the clips still means the clips
    let r = s.execute("presets.applyAtCut", json!({"preset": name, "time": cut.0, "adjustment": false})).unwrap();
    assert!(r["applied"].is_array(), "{r}");
    let _ = std::fs::remove_dir_all(root);
}
