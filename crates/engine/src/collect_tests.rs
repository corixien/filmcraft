//! Project folders and Collect Media: the footage ends up inside the folder, the project keeps the new
//! paths when it is saved and opened again, and a moved project folder still finds its media.

use filmcraft_media::DemoScene;
use filmcraft_project::{ItemId, MediaRef};
use serde_json::json;

use crate::Session;
use crate::media_test_util::{make_movie, session_with, tmp_dir};

fn media_path(s: &Session, id: ItemId) -> String {
    match &s.project.item(id).unwrap().as_media().unwrap().media {
        MediaRef::File { path } => path.clone(),
        other => panic!("not a file: {other:?}"),
    }
}

fn reopen(path: &str) -> Session {
    let mut s = Session::default();
    s.execute("file.open", json!({"path": path})).unwrap();
    s
}

#[test]
fn a_project_folder_holds_the_project_and_collected_copies_which_survive_reopening_and_moving() {
    let root = tmp_dir("collect-copy");
    let original = root.join("shots").join("a.mov");
    std::fs::create_dir_all(original.parent().unwrap()).unwrap();
    make_movie(&original, DemoScene::Aurora, 160, 90, 12);
    let (mut s, items, _) = session_with(&[&original]);

    let parent = root.join("Projects");
    let r = s.execute("file.saveAsProjectFolder", json!({"name": "My Film", "parent": parent.to_string_lossy(), "collect": "copy"})).unwrap();
    let folder = parent.join("My Film");
    let project = folder.join("My Film.fcproj");
    assert!(project.is_file(), "{r}");
    assert!(folder.join("exports").is_dir() && folder.join("notes").is_dir());
    let linked = media_path(&s, items[0]);
    assert!(std::path::Path::new(&linked).starts_with(folder.join("footage")), "{linked}");
    assert!(original.is_file(), "a copy keeps the original");
    assert_eq!(r["collected"]["saved"], json!(true));

    // the saved project names the media relative to itself, so reopening finds it
    let reopened = reopen(&project.to_string_lossy());
    assert!(std::path::Path::new(&media_path(&reopened, items[0])).starts_with(folder.join("footage")));

    // moving the whole folder keeps the media with the project (the original is not needed)
    // (Windows will not rename a folder whose files sessions still hold open)
    drop((s, reopened));
    let moved = root.join("Elsewhere");
    std::fs::rename(&folder, &moved).unwrap();
    std::fs::remove_file(&original).unwrap();
    let again = reopen(&moved.join("My Film.fcproj").to_string_lossy());
    let path = media_path(&again, items[0]);
    assert!(std::path::Path::new(&path).starts_with(moved.join("footage")), "{path}");
    assert!(std::path::Path::new(&path).is_file());

    // a second run has nothing left to do
    let mut s2 = again;
    let r2 = s2.execute("media.collect", json!({})).unwrap();
    assert_eq!(r2["copied"], json!([]));
    assert_eq!(r2["skipped"].as_array().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn moving_deletes_the_original_only_after_the_copy_is_linked_and_never_overwrites_a_project() {
    let root = tmp_dir("collect-move");
    let original = root.join("a.mov");
    make_movie(&original, DemoScene::Aurora, 160, 90, 12);
    let (mut s, items, _) = session_with(&[&original]);
    let parent = root.join("P");
    let args = json!({"name": "Film", "parent": parent.to_string_lossy(), "collect": "move"});
    let r = s.execute("file.saveAsProjectFolder", args.clone()).unwrap();
    assert!(!original.exists(), "{r}");
    assert!(std::path::Path::new(&media_path(&s, items[0])).is_file());
    // the project file exists now: the same name is refused, nothing is overwritten
    assert!(s.execute("file.saveAsProjectFolder", args).is_err());
    // an unsaved project has no folder to collect into
    let (mut fresh, ..) = session_with(&[&parent.join("Film").join("footage").join("a.mov")]);
    assert!(fresh.execute("media.collect", json!({})).is_err());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_project_name_becomes_a_safe_folder_name() {
    assert_eq!(crate::collect::folder_name("a/b:c?"), "a_b_c_");
    assert_eq!(crate::collect::folder_name("  ..  "), "Untitled");
}
