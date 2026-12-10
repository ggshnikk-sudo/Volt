use std::fs;

use volt::hash;
use volt::history::ChangeKind;
use volt::i18n::Locale;
use volt::path::RawPath;
use volt::repo::Repo;

#[test]
fn init_add_and_verify() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();

    let file = root.join("data.bin");
    let payload = b"volt keeps metadata in SQL, not in the filesystem".repeat(64);
    fs::write(&file, &payload).unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o751)).unwrap();
    }

    let first = repo.add(std::slice::from_ref(&file)).unwrap();
    assert_eq!(first.files, 1);
    assert!(first.total_chunks >= 1);
    assert_eq!(first.new_chunks, first.total_chunks);

    let entries = repo.list_entries().unwrap();
    let entry = entries.iter().find(|row| row.path == "data.bin").unwrap();
    assert_eq!(entry.kind, "file");
    assert_eq!(entry.size, payload.len() as u64);
    #[cfg(unix)]
    assert_eq!(entry.mode & 0o7777, 0o751);

    let (id, chunks, size) = repo.inspect_file(&file).unwrap();
    assert_eq!(chunks, first.total_chunks);
    assert_eq!(size, payload.len() as u64);
    assert_eq!(entry.file_id.as_deref().unwrap(), &id[..]);

    let report = repo.doctor().unwrap();
    assert!(report.is_ok(), "{report:?}");

    let second = repo.add(std::slice::from_ref(&file)).unwrap();
    assert_eq!(second.new_chunks, 0, "re-adding must reuse existing chunks");
    assert_eq!(repo.doctor().unwrap().checked, first.total_chunks);
}

#[test]
fn discover_from_nested_directory() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();

    let nested = root.join("a/b");
    fs::create_dir_all(&nested).unwrap();
    let file = nested.join("hello.txt");
    fs::write(&file, b"hello").unwrap();

    let found = Repo::discover(&nested).unwrap();
    assert_eq!(found.root, repo.root);
    repo.add(std::slice::from_ref(&nested)).unwrap();

    let entries = Repo::discover(&nested).unwrap().list_entries().unwrap();
    assert!(entries.iter().any(|row| row.path == "a/b/hello.txt"));
    assert!(entries
        .iter()
        .any(|row| row.path == "a/b" && row.kind == "dir"));
}

#[test]
fn gc_packs_chunks_and_doctor_reads_them_back() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();

    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let payload: Vec<u8> = (0..5 * 1024 * 1024)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect();
    let file = root.join("large.bin");
    fs::write(&file, &payload).unwrap();

    let added = repo.add(std::slice::from_ref(&file)).unwrap();
    assert!(
        added.total_chunks > 2,
        "expected multiple chunks, got {}",
        added.total_chunks
    );
    assert!(repo.doctor().unwrap().is_ok());

    let report = repo.gc().unwrap();
    assert_eq!(report.packs, 1);
    assert_eq!(report.chunks, added.total_chunks);
    assert_eq!(report.loose_removed, added.total_chunks);
    assert!(
        repo.doctor().unwrap().is_ok(),
        "doctor must read packed chunks"
    );

    let second = repo.add(std::slice::from_ref(&file)).unwrap();
    assert_eq!(
        second.new_chunks, 0,
        "packed chunks must be reused, not re-written"
    );
}

#[test]
fn locale_is_loaded_from_repository_config() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    Repo::init(&root).unwrap();
    assert_eq!(Repo::discover(&root).unwrap().locale(), Locale::En);

    let config_path = root.join(".volt/config.toml");
    let text = fs::read_to_string(&config_path).unwrap();
    fs::write(
        &config_path,
        text.replace("locale = \"en\"", "locale = \"ru\""),
    )
    .unwrap();

    assert_eq!(Repo::discover(&root).unwrap().locale(), Locale::Ru);
}

#[cfg(unix)]
#[test]
fn symlinks_are_recorded_without_following() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    fs::write(root.join("target.txt"), b"target").unwrap();
    symlink("target.txt", root.join("link.txt")).unwrap();

    repo.add(&[root.join("link.txt")]).unwrap();
    let entries = repo.list_entries().unwrap();
    let link = entries.iter().find(|row| row.path == "link.txt").unwrap();
    assert_eq!(link.kind, "symlink");
    assert_eq!(link.symlink_target.as_deref(), Some("target.txt"));
}

#[test]
fn commit_snapshots_index_and_log_tracks_parents() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let file = root.join("a.txt");

    fs::write(&file, "one").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    let first = repo.commit("first").unwrap();
    assert_eq!(first.parent, None);
    assert_eq!(first.entries, 1);
    assert_eq!(repo.log().unwrap().len(), 1);
    assert!(repo.status().unwrap().is_clean());

    fs::write(&file, "two").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    let second = repo.commit("second").unwrap();
    assert_eq!(second.parent, Some(first.id));

    let commits = repo.log().unwrap();
    assert_eq!(commits.len(), 2);
    assert_eq!(commits[0].message, "second");
    assert_eq!(commits[1].message, "first");
    assert!(repo.status().unwrap().is_clean());
    assert!(repo.diff(false).unwrap().is_empty());
    assert!(repo.diff(true).unwrap().is_empty());
}

#[test]
fn status_and_diff_separate_staged_from_unstaged() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let file = root.join("a.txt");

    fs::write(&file, "one").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();

    fs::write(&file, "two").unwrap();
    let before_add = repo.status().unwrap();
    assert!(before_add.staged.is_empty());
    assert_eq!(before_add.unstaged.len(), 1);
    assert_eq!(before_add.unstaged[0].kind, ChangeKind::Content);

    repo.add(std::slice::from_ref(&file)).unwrap();
    let after_add = repo.status().unwrap();
    assert_eq!(after_add.staged.len(), 1);
    assert_eq!(after_add.staged[0].kind, ChangeKind::Content);
    assert!(after_add.unstaged.is_empty());

    let working_diff = repo.diff(false).unwrap();
    let staged_diff = repo.diff(true).unwrap();
    assert_eq!(working_diff.len(), 1);
    assert_eq!(staged_diff.len(), 1);
    assert_eq!(working_diff[0].kind, ChangeKind::Content);
    assert_ne!(working_diff[0].old_id(), working_diff[0].new_id());
}

#[test]
fn add_all_stages_deletions_and_status_lists_untracked() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let file = root.join("gone.txt");

    fs::write(&file, "delete me").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("with file").unwrap();

    fs::remove_file(&file).unwrap();
    fs::write(root.join("new.txt"), "untracked").unwrap();

    let before = repo.status().unwrap();
    assert!(before.untracked.iter().any(|path| path == "new.txt"));

    let added = repo.add_all().unwrap();
    assert_eq!(added.removed, 1);

    let after = repo.status().unwrap();
    assert!(after
        .staged
        .iter()
        .any(|change| { change.kind == ChangeKind::Deleted && change.path == "gone.txt" }));
    assert!(after
        .staged
        .iter()
        .any(|change| { change.kind == ChangeKind::Added && change.path == "new.txt" }));
    assert!(after.untracked.is_empty());

    repo.commit("stage all").unwrap();
    assert_eq!(repo.log().unwrap().len(), 2);
}

#[cfg(unix)]
#[test]
fn metadata_only_changes_are_reported() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let file = root.join("mode.txt");

    fs::write(&file, "same content").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();

    fs::set_permissions(&file, fs::Permissions::from_mode(0o751)).unwrap();
    let report = repo.status().unwrap();
    let change = report
        .unstaged
        .iter()
        .find(|change| change.path == "mode.txt")
        .unwrap();
    assert_eq!(change.kind, ChangeKind::Metadata);
    assert_eq!(
        change.old.as_ref().unwrap().mode & 0o7777,
        0o100644 & 0o7777
    );
    assert_eq!(change.new.as_ref().unwrap().mode & 0o7777, 0o751);
}

#[test]
fn deleting_the_last_file_can_be_committed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let file = root.join("only.txt");

    fs::write(&file, "only").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("add").unwrap();

    fs::remove_file(&file).unwrap();
    let staged = repo.add_all().unwrap();
    assert_eq!(staged.removed, 1);
    assert!(repo.list_entries().unwrap().is_empty());

    repo.commit("remove all").unwrap();
    assert_eq!(repo.log().unwrap().len(), 2);
    assert!(repo.status().unwrap().is_clean());
    assert!(repo.diff(false).unwrap().is_empty());
}

#[test]
fn branch_checkout_restores_content_and_mode() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let file = root.join("a.txt");

    fs::write(&file, "one").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o751)).unwrap();
    }
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();

    repo.create_branch("feature").unwrap();
    repo.checkout("feature").unwrap();
    fs::write(&file, "two").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    }
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("feature change").unwrap();

    let main = repo.checkout("main").unwrap();
    assert_eq!(main.branch, "main");
    assert_eq!(fs::read_to_string(&file).unwrap(), "one");
    assert!(repo.status().unwrap().is_clean());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&file).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode, 0o751);
    }

    let feature = repo.checkout("feature").unwrap();
    assert_eq!(feature.branch, "feature");
    assert_eq!(fs::read_to_string(&file).unwrap(), "two");
    assert!(repo.status().unwrap().is_clean());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&file).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode, 0o644);
    }
}

#[test]
fn checkout_refuses_dirty_worktree_and_restore_force_discards() {
    use volt::error::Error;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let file = root.join("a.txt");
    let path = vec!["a.txt".to_string()];

    fs::write(&file, "base").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();
    repo.create_branch("other").unwrap();

    fs::write(&file, "dirty").unwrap();
    assert!(matches!(repo.checkout("other"), Err(Error::DirtyWorktree)));
    assert!(matches!(
        repo.restore("HEAD", &path, false),
        Err(Error::DirtyWorktree)
    ));

    let restored = repo.restore("HEAD", &path, true).unwrap();
    assert_eq!(restored.applied.restored, 1);
    assert_eq!(fs::read_to_string(&file).unwrap(), "base");
    assert!(repo.status().unwrap().is_clean());

    let switched = repo.checkout("other").unwrap();
    assert_eq!(switched.branch, "other");
    assert!(repo.status().unwrap().is_clean());
}

#[test]
fn restore_reads_chunks_from_packs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let file = root.join("big.bin");
    let payload = b"packed chunks still restore".repeat(4096);

    fs::write(&file, &payload).unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("packed").unwrap();
    assert!(repo.gc().unwrap().chunks > 0);

    fs::remove_file(&file).unwrap();
    let commit_id = repo.log().unwrap()[0].id;
    let prefix = hash::to_hex(&commit_id[..8]);
    let restored = repo
        .restore(&prefix, &["big.bin".to_string()], true)
        .unwrap();
    assert_eq!(restored.applied.restored, 1);
    assert_eq!(fs::read(&file).unwrap(), payload);
    assert!(repo.status().unwrap().is_clean());
    assert!(repo.doctor().unwrap().is_ok());
}

#[cfg(unix)]
#[test]
fn restore_preserves_symlink_targets() {
    use std::os::unix::fs::symlink;
    use volt::error::Error;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let target = root.join("target.txt");
    let link = root.join("link.txt");

    fs::write(&target, "target").unwrap();
    symlink("target.txt", &link).unwrap();
    repo.add_all().unwrap();
    repo.commit("links").unwrap();

    fs::remove_file(&link).unwrap();
    symlink("missing.txt", &link).unwrap();
    assert!(matches!(
        repo.restore("HEAD", &["link.txt".to_string()], false),
        Err(Error::DirtyWorktree)
    ));

    repo.restore("HEAD", &["link.txt".to_string()], true)
        .unwrap();
    assert_eq!(fs::read_link(&link).unwrap().to_str(), Some("target.txt"));
    assert!(repo.status().unwrap().is_clean());
}

#[test]
fn branch_listing_and_delete_guard() {
    use volt::error::Error;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let file = root.join("a.txt");

    fs::write(&file, "one").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();
    repo.create_branch("topic").unwrap();

    let names: Vec<String> = repo
        .list_branches()
        .unwrap()
        .into_iter()
        .map(|row| row.0)
        .collect();
    assert!(names.iter().any(|name| name == "main"));
    assert!(names.iter().any(|name| name == "topic"));
    assert_eq!(repo.current_branch().unwrap(), "main");
    assert!(matches!(
        repo.delete_branch("main"),
        Err(Error::CurrentBranch(_))
    ));

    repo.delete_branch("topic").unwrap();
    let names: Vec<String> = repo
        .list_branches()
        .unwrap()
        .into_iter()
        .map(|row| row.0)
        .collect();
    assert!(!names.iter().any(|name| name == "topic"));
}

#[cfg(windows)]
#[test]
fn windows_attributes_are_staged_and_restored_from_packs() {
    use std::os::windows::fs::MetadataExt;
    use volt::meta::xattrs;

    const HIDDEN: u32 = 0x0000_0002;
    const ARCHIVE: u32 = 0x0000_0020;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let file = root.join("attrs.txt");

    fs::write(&file, "payload").unwrap();
    xattrs::set_file_attributes(&file, HIDDEN | ARCHIVE).unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("hidden").unwrap();
    let stored = repo
        .list_entries()
        .unwrap()
        .into_iter()
        .find(|entry| entry.path == "attrs.txt")
        .unwrap()
        .xattrs;
    assert!(stored.is_some());

    xattrs::set_file_attributes(&file, ARCHIVE).unwrap();
    let report = repo.status().unwrap();
    let change = report
        .unstaged
        .iter()
        .find(|change| change.path == "attrs.txt")
        .unwrap();
    assert_eq!(change.kind, ChangeKind::Metadata);

    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("visible").unwrap();
    assert!(repo.gc().unwrap().chunks > 0);

    fs::remove_file(&file).unwrap();
    let restored = repo
        .restore("HEAD", &["attrs.txt".to_string()], true)
        .unwrap();
    assert_eq!(restored.applied.restored, 1);
    let attributes = fs::symlink_metadata(&file).unwrap().file_attributes();
    assert_eq!(attributes & (HIDDEN | ARCHIVE), ARCHIVE);
    assert!(repo.status().unwrap().is_clean());
}

#[test]
fn add_creates_reuses_and_rebuilds_vcdiff_cache() {
    fn pseudo_random(len: usize) -> Vec<u8> {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        (0..len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 24) as u8
            })
            .collect()
    }

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    repo.config.chunking.min_size = 64 * 1024;
    repo.config.chunking.avg_size = 128 * 1024;
    repo.config.chunking.max_size = 256 * 1024;

    let base_data = pseudo_random(1024 * 1024);
    fs::write(root.join("base.bin"), &base_data).unwrap();
    repo.add(std::slice::from_ref(&root.join("base.bin")))
        .unwrap();
    repo.commit("base").unwrap();

    let mut target = base_data.clone();
    target.splice(
        512 * 1024..512 * 1024 + 64,
        b"volt delta cache".iter().copied(),
    );
    fs::write(root.join("target.bin"), &target).unwrap();

    let first = repo
        .add(std::slice::from_ref(&root.join("target.bin")))
        .unwrap();
    assert_eq!(first.deltas_created, 1);
    repo.commit("target").unwrap();
    assert!(repo.gc().unwrap().chunks > 0);
    assert!(repo.delta_stats().unwrap().0 >= 1);

    let entries = repo.list_entries().unwrap();
    let base_id: volt::hash::Hash = entries
        .iter()
        .find(|entry| entry.path == "base.bin")
        .unwrap()
        .file_id
        .as_ref()
        .unwrap()
        .as_slice()
        .try_into()
        .unwrap();
    let target_id: volt::hash::Hash = entries
        .iter()
        .find(|entry| entry.path == "target.bin")
        .unwrap()
        .file_id
        .as_ref()
        .unwrap()
        .as_slice()
        .try_into()
        .unwrap();
    let delta_path = repo.deltas().path(&base_id, &target_id);
    assert!(delta_path.exists());

    let second = repo
        .add(std::slice::from_ref(&root.join("target.bin")))
        .unwrap();
    assert_eq!(second.deltas_created, 0);
    assert_eq!(second.deltas_reused, 1);

    fs::remove_file(&delta_path).unwrap();
    let third = repo
        .add(std::slice::from_ref(&root.join("target.bin")))
        .unwrap();
    assert_eq!(third.deltas_created, 1);
    assert!(delta_path.exists());
    assert!(repo.status().unwrap().is_clean());
}

#[cfg(windows)]
#[test]
fn restore_restores_nested_directory_mtimes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let nested = root.join("sub\\deep");

    fs::create_dir_all(&nested).unwrap();
    fs::write(nested.join("a.txt"), "nested").unwrap();
    repo.add_all().unwrap();
    repo.commit("nested").unwrap();
    assert!(repo.status().unwrap().is_clean());
    let before = fs::metadata(&nested).unwrap().modified().unwrap();

    fs::remove_dir_all(root.join("sub")).unwrap();
    let restored = repo.restore("HEAD", &["sub".to_string()], true).unwrap();
    assert_eq!(restored.applied.restored, 3);
    assert_eq!(restored.applied.metadata_skipped, 0);
    let after = fs::metadata(&nested).unwrap().modified().unwrap();
    assert_eq!(before, after);
    assert!(repo.status().unwrap().is_clean());
}

#[test]
fn merge_fast_forwards_a_descendant_branch() {
    use volt::repo::MergeOutcome;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let a = root.join("a.txt");

    fs::write(&a, "one").unwrap();
    repo.add(std::slice::from_ref(&a)).unwrap();
    repo.commit("base").unwrap();

    repo.create_branch("feature").unwrap();
    repo.checkout("feature").unwrap();
    let b = root.join("b.txt");
    fs::write(&b, "from feature").unwrap();
    repo.add(std::slice::from_ref(&b)).unwrap();
    let feature = repo.commit("feature").unwrap();

    repo.checkout("main").unwrap();
    let merged = repo.merge("feature", None).unwrap();
    assert_eq!(merged.outcome, MergeOutcome::FastForward);
    assert_eq!(merged.commit, feature.id);
    assert_eq!(fs::read_to_string(&b).unwrap(), "from feature");
    assert_eq!(repo.current_branch().unwrap(), "main");
    assert_eq!(repo.log().unwrap()[0].id, feature.id);
    assert!(repo.status().unwrap().is_clean());
}

#[test]
fn merge_combines_independent_changes_and_keeps_all_parents() {
    use volt::repo::MergeOutcome;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let a = root.join("a.txt");
    let c = root.join("c.txt");

    fs::write(&a, "base").unwrap();
    repo.add(std::slice::from_ref(&a)).unwrap();
    repo.commit("base").unwrap();

    repo.create_branch("feature").unwrap();
    repo.checkout("feature").unwrap();
    fs::write(&c, "from feature").unwrap();
    repo.add(std::slice::from_ref(&c)).unwrap();
    let feature = repo.commit("feature").unwrap();

    repo.checkout("main").unwrap();
    fs::write(&a, "from main").unwrap();
    repo.add(std::slice::from_ref(&a)).unwrap();
    let main = repo.commit("main").unwrap();

    // A unique commit prefix must be accepted as a merge source.
    let prefix = hash::to_hex(&feature.id[..8]);
    let merged = repo.merge(&prefix, Some("join")).unwrap();
    assert_eq!(merged.outcome, MergeOutcome::Clean);
    assert_eq!(merged.parents, vec![main.id, feature.id]);
    assert_eq!(fs::read_to_string(&a).unwrap(), "from main");
    assert_eq!(fs::read_to_string(&c).unwrap(), "from feature");

    let log = repo.log().unwrap();
    assert_eq!(log.len(), 4);
    assert_eq!(log[0].message, "join");
    assert_eq!(log[0].parents, vec![main.id, feature.id]);
    let mut branches = vec![log[1].id, log[2].id];
    branches.sort();
    let mut expected = vec![main.id, feature.id];
    expected.sort();
    assert_eq!(branches, expected);
    assert_eq!(log[3].message, "base");
    assert!(repo.status().unwrap().is_clean());
}

#[cfg(unix)]
#[test]
fn merge_combines_metadata_from_one_side_with_content_from_the_other() {
    use std::os::unix::fs::PermissionsExt;
    use volt::repo::MergeOutcome;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let file = root.join("mode.txt");

    fs::write(&file, "same content").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();

    repo.create_branch("chmod").unwrap();
    repo.checkout("chmod").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o751)).unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("chmod").unwrap();

    repo.checkout("main").unwrap();
    fs::write(&file, "new content").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    let main = repo.commit("content").unwrap();

    let merged = repo.merge("chmod", None).unwrap();
    assert_eq!(merged.outcome, MergeOutcome::Clean);
    assert_eq!(merged.parents[0], main.id);
    assert_eq!(fs::read_to_string(&file).unwrap(), "new content");
    let mode = fs::metadata(&file).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode, 0o751, "independent chmod must survive the merge");
    assert!(repo.status().unwrap().is_clean());
}

#[test]
fn merge_conflict_keeps_ours_and_is_resolved_by_staging() {
    use volt::error::Error;
    use volt::repo::MergeOutcome;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let file = root.join("a.txt");

    fs::write(&file, "base").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();

    repo.create_branch("feature").unwrap();
    repo.checkout("feature").unwrap();
    fs::write(&file, "theirs").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    let feature = repo.commit("theirs").unwrap();

    repo.checkout("main").unwrap();
    fs::write(&file, "ours").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    let main = repo.commit("ours").unwrap();

    let conflicted = repo.merge("feature", None).unwrap();
    assert_eq!(conflicted.outcome, MergeOutcome::Conflicts);
    assert_eq!(conflicted.conflicts.len(), 1);
    assert_eq!(conflicted.conflicts[0].path, "a.txt");
    assert!(conflicted.conflicts[0].reason.contains("content"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "ours");
    assert_eq!(repo.status().unwrap().conflicts.len(), 1);
    assert!(repo.conflicts().unwrap().iter().any(|c| c.path == "a.txt"));
    assert!(matches!(
        repo.merge_continue(None),
        Err(Error::UnresolvedConflicts(1))
    ));
    assert!(matches!(
        repo.commit("blocked"),
        Err(Error::MergeInProgress)
    ));
    assert!(matches!(repo.checkout("main"), Err(Error::MergeInProgress)));
    assert!(matches!(
        repo.merge("feature", None),
        Err(Error::MergeInProgress)
    ));

    fs::write(&file, "resolved").unwrap();
    let staged = repo.add(std::slice::from_ref(&file)).unwrap();
    assert_eq!(staged.resolved, 1);
    assert!(repo.conflicts().unwrap().is_empty());
    assert!(repo.status().unwrap().conflicts.is_empty());

    let continued = repo.merge_continue(None).unwrap();
    assert_eq!(continued.outcome, MergeOutcome::Clean);
    assert_eq!(continued.parents, vec![main.id, feature.id]);
    assert_eq!(fs::read_to_string(&file).unwrap(), "resolved");
    assert!(repo.status().unwrap().is_clean());
    assert_eq!(repo.log().unwrap()[0].parents, vec![main.id, feature.id]);
}

#[test]
fn merge_abort_restores_head_and_clears_conflicts() {
    use volt::error::Error;
    use volt::repo::MergeOutcome;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let file = root.join("a.txt");

    fs::write(&file, "base").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();

    repo.create_branch("feature").unwrap();
    repo.checkout("feature").unwrap();
    fs::write(&file, "theirs").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("theirs").unwrap();

    repo.checkout("main").unwrap();
    fs::write(&file, "ours").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    let main = repo.commit("ours").unwrap();

    assert_eq!(
        repo.merge("feature", None).unwrap().outcome,
        MergeOutcome::Conflicts
    );
    let aborted = repo.merge_abort().unwrap();
    assert_eq!(aborted.outcome, MergeOutcome::Aborted);
    assert_eq!(fs::read_to_string(&file).unwrap(), "ours");
    assert!(repo.conflicts().unwrap().is_empty());
    assert!(repo.status().unwrap().is_clean());
    assert_eq!(repo.log().unwrap()[0].id, main.id);
    assert!(matches!(
        repo.merge_continue(None),
        Err(Error::NoMergeInProgress)
    ));
}

#[test]
fn legacy_commit_hashes_and_parent_fallback_are_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let file = root.join("a.txt");

    fs::write(&file, "one").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    let first = repo.commit("first").unwrap();
    fs::write(&file, "two").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("second").unwrap();

    let log = repo.log().unwrap();
    assert_eq!(log.len(), 2);
    assert!(log[1].parents.is_empty());
    assert_eq!(log[0].parents, vec![first.id]);
    for commit in &log {
        let recomputed = match commit.parent {
            Some(parent) => volt::history::commit_hash(
                Some(&parent),
                &commit.tree_id,
                &commit.message,
                &commit.author,
                commit.created_at,
            ),
            None => volt::history::commit_hash(
                None,
                &commit.tree_id,
                &commit.message,
                &commit.author,
                commit.created_at,
            ),
        };
        assert_eq!(recomputed, commit.id, "legacy commit ID must not change");
    }

    // Repositories written before commit_parents existed still expose parents.
    {
        let db = rusqlite::Connection::open(root.join(".volt/meta.sqlite3")).unwrap();
        db.execute("DELETE FROM commit_parents", []).unwrap();
    }
    let repo = Repo::discover(&root).unwrap();
    let log = repo.log().unwrap();
    assert!(log[1].parents.is_empty());
    assert_eq!(log[0].parents, vec![first.id]);
}

#[test]
fn resolve_takes_one_side_and_finishes_the_merge() {
    use std::path::PathBuf;
    use volt::error::Error;
    use volt::repo::{MergeOutcome, ResolveSide};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let file = root.join("a.txt");

    fs::write(&file, "base").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();

    repo.create_branch("feature").unwrap();
    repo.checkout("feature").unwrap();
    fs::write(&file, "theirs").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    let feature = repo.commit("theirs").unwrap();

    repo.checkout("main").unwrap();
    fs::write(&file, "ours").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    let main = repo.commit("ours").unwrap();

    assert!(matches!(
        repo.resolve(ResolveSide::Ours, &[PathBuf::from("a.txt")]),
        Err(Error::NoMergeInProgress)
    ));
    assert_eq!(
        repo.merge("feature", None).unwrap().outcome,
        MergeOutcome::Conflicts
    );
    assert!(matches!(
        repo.resolve(ResolveSide::Ours, &[PathBuf::from("missing.txt")]),
        Err(Error::PathNotConflicted(_))
    ));

    let resolved = repo
        .resolve(ResolveSide::Theirs, &[PathBuf::from("a.txt")])
        .unwrap();
    assert_eq!(resolved.resolved, 1);
    assert_eq!(resolved.removed, 0);
    assert_eq!(fs::read_to_string(&file).unwrap(), "theirs");
    assert!(repo.conflicts().unwrap().is_empty());
    assert!(repo.status().unwrap().conflicts.is_empty());

    let continued = repo.merge_continue(None).unwrap();
    assert_eq!(continued.outcome, MergeOutcome::Clean);
    assert_eq!(continued.parents, vec![main.id, feature.id]);
    assert!(repo.status().unwrap().is_clean());
}

#[test]
fn resolve_all_chooses_ours_for_every_conflict() {
    use volt::repo::{MergeOutcome, ResolveSide};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let a = root.join("a.txt");
    let b = root.join("b.txt");

    fs::write(&a, "base a").unwrap();
    fs::write(&b, "base b").unwrap();
    repo.add_all().unwrap();
    repo.commit("base").unwrap();

    repo.create_branch("feature").unwrap();
    repo.checkout("feature").unwrap();
    fs::write(&a, "theirs a").unwrap();
    fs::write(&b, "theirs b").unwrap();
    repo.add_all().unwrap();
    repo.commit("theirs").unwrap();

    repo.checkout("main").unwrap();
    fs::write(&a, "ours a").unwrap();
    fs::write(&b, "ours b").unwrap();
    repo.add_all().unwrap();
    let main = repo.commit("ours").unwrap();

    assert_eq!(
        repo.merge("feature", None).unwrap().outcome,
        MergeOutcome::Conflicts
    );
    assert_eq!(repo.conflicts().unwrap().len(), 2);
    let resolved = repo.resolve_all(ResolveSide::Ours).unwrap();
    assert_eq!(resolved.resolved, 2);
    assert_eq!(fs::read_to_string(&a).unwrap(), "ours a");
    assert_eq!(fs::read_to_string(&b).unwrap(), "ours b");
    assert_eq!(repo.merge_continue(None).unwrap().parents[0], main.id);
    assert!(repo.status().unwrap().is_clean());
}

#[test]
fn resolve_deleted_side_removes_the_path() {
    use std::path::PathBuf;
    use volt::repo::{MergeOutcome, ResolveSide};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let file = root.join("a.txt");

    fs::write(&file, "base").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();

    repo.create_branch("feature").unwrap();
    repo.checkout("feature").unwrap();
    fs::remove_file(&file).unwrap();
    repo.add_all().unwrap();
    repo.commit("deleted").unwrap();

    repo.checkout("main").unwrap();
    fs::write(&file, "ours").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("modified").unwrap();

    let conflicted = repo.merge("feature", None).unwrap();
    assert_eq!(conflicted.outcome, MergeOutcome::Conflicts);
    assert_eq!(conflicted.conflicts[0].reason, "delete_modify");

    let resolved = repo
        .resolve(ResolveSide::Theirs, &[PathBuf::from("a.txt")])
        .unwrap();
    assert_eq!(resolved.resolved, 1);
    assert_eq!(resolved.removed, 1);
    assert!(!file.exists());
    assert!(repo.list_entries().unwrap().is_empty());
    repo.merge_continue(None).unwrap();
    assert!(repo.list_entries().unwrap().is_empty());
    assert!(repo.status().unwrap().is_clean());
}

#[test]
fn merge_stage_copies_are_written_and_cleaned_up() {
    use std::path::PathBuf;
    use volt::repo::{MergeOutcome, ResolveSide};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let file = root.join("a.txt");

    fs::write(&file, "base").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();

    repo.create_branch("feature").unwrap();
    repo.checkout("feature").unwrap();
    fs::write(&file, "theirs").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("theirs").unwrap();

    repo.checkout("main").unwrap();
    fs::write(&file, "ours").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("ours").unwrap();
    assert_eq!(
        repo.merge("feature", None).unwrap().outcome,
        MergeOutcome::Conflicts
    );

    let stages = root.join(".volt/conflicts");
    assert_eq!(repo.write_merge_stages().unwrap(), 3);
    assert_eq!(
        fs::read_to_string(stages.join("a.txt.base")).unwrap(),
        "base"
    );
    assert_eq!(
        fs::read_to_string(stages.join("a.txt.ours")).unwrap(),
        "ours"
    );
    assert_eq!(
        fs::read_to_string(stages.join("a.txt.theirs")).unwrap(),
        "theirs"
    );
    assert!(!repo.status().unwrap().is_clean());

    repo.resolve(ResolveSide::Ours, &[PathBuf::from("a.txt")])
        .unwrap();
    repo.merge_continue(None).unwrap();
    assert!(!stages.exists());
}

#[cfg(unix)]
#[test]
fn unix_xattrs_roundtrip_for_files_and_symlinks() {
    use std::os::unix::fs::symlink;
    use volt::meta::metadata::Kind;
    use volt::meta::xattrs;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    let file = root.join("attrs.txt");
    fs::write(&file, "payload").unwrap();

    let first = xattrs::encode(&[(b"user.volt.test".to_vec(), b"one".to_vec())])
        .unwrap()
        .unwrap();
    let second = xattrs::encode(&[(b"user.volt.test".to_vec(), b"two".to_vec())])
        .unwrap()
        .unwrap();
    if !xattrs::restore(&file, Some(&first), "file").unwrap() {
        // Filesystem does not support user xattrs; nothing to verify here.
        return;
    }
    assert_eq!(
        xattrs::capture(&file, Kind::File).unwrap(),
        Some(first.clone())
    );

    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("xattrs").unwrap();

    xattrs::restore(&file, Some(&second), "file").unwrap();
    let report = repo.status().unwrap();
    let change = report
        .unstaged
        .iter()
        .find(|change| change.path == "attrs.txt")
        .unwrap();
    assert_eq!(change.kind, ChangeKind::Metadata);

    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("xattrs changed").unwrap();
    assert!(repo.gc().unwrap().chunks > 0);

    fs::remove_file(&file).unwrap();
    repo.restore("HEAD", &["attrs.txt".to_string()], true)
        .unwrap();
    assert_eq!(
        xattrs::capture(&file, Kind::File).unwrap(),
        Some(second.clone())
    );
    assert!(repo.status().unwrap().is_clean());

    let link = root.join("link.txt");
    symlink("attrs.txt", &link).unwrap();
    let link_attrs = xattrs::encode(&[(b"user.volt.link".to_vec(), b"yes".to_vec())])
        .unwrap()
        .unwrap();
    if !xattrs::restore(&link, Some(&link_attrs), "symlink").unwrap() {
        return;
    }
    assert_eq!(
        xattrs::capture(&link, Kind::Symlink).unwrap(),
        Some(link_attrs.clone())
    );
    repo.add_all().unwrap();
    repo.commit("link xattrs").unwrap();

    xattrs::restore(&link, None, "symlink").unwrap();
    assert_eq!(xattrs::capture(&link, Kind::Symlink).unwrap(), None);
    repo.restore("HEAD", &["link.txt".to_string()], true)
        .unwrap();
    assert_eq!(
        xattrs::capture(&link, Kind::Symlink).unwrap(),
        Some(link_attrs)
    );
    assert!(repo.status().unwrap().is_clean());
}

fn fill_pseudo_random(state: &mut u64, buf: &mut [u8]) {
    for byte in buf {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *byte = (*state >> 24) as u8;
    }
}

fn pseudo_random(len: usize) -> Vec<u8> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut data = vec![0u8; len];
    fill_pseudo_random(&mut state, &mut data);
    data
}

#[test]
fn large_file_stress_survives_add_doctor_gc_and_restore() {
    use std::io::{BufReader, BufWriter, Read, Write};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    repo.config.chunking.min_size = 32 * 1024;
    repo.config.chunking.avg_size = 64 * 1024;
    repo.config.chunking.max_size = 128 * 1024;
    // 64 MiB of incompressible data: many chunks, no giant in-memory delta.
    repo.config.storage.deltas_enabled = false;

    let file = root.join("big.bin");
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut expected = blake3::Hasher::new();
    {
        let mut out = BufWriter::new(fs::File::create(&file).unwrap());
        let mut block = vec![0u8; 64 * 1024];
        for _ in 0..1024 {
            fill_pseudo_random(&mut state, &mut block);
            out.write_all(&block).unwrap();
            expected.update(&block);
        }
        out.flush().unwrap();
    }
    let expected = expected.finalize();

    let added = repo.add(std::slice::from_ref(&file)).unwrap();
    assert_eq!(added.files, 1);
    assert!(added.total_chunks >= 512, "chunks={}", added.total_chunks);
    assert_eq!(added.new_chunks, added.total_chunks);
    assert_eq!(added.healed_chunks, 0);

    let checked = repo.doctor().unwrap();
    assert_eq!(checked.checked, added.total_chunks);
    assert!(checked.is_ok());

    repo.commit("big").unwrap();
    let packed = repo.gc().unwrap();
    assert_eq!(packed.chunks, added.total_chunks);
    assert!(repo.doctor().unwrap().is_ok());

    fs::remove_file(&file).unwrap();
    repo.restore("HEAD", &[], true).unwrap();

    let mut got = blake3::Hasher::new();
    let mut reader = BufReader::new(fs::File::open(&file).unwrap());
    let mut block = vec![0u8; 64 * 1024];
    loop {
        let read = reader.read(&mut block).unwrap();
        if read == 0 {
            break;
        }
        got.update(&block[..read]);
    }
    assert_eq!(got.finalize(), expected);
}

#[test]
fn stale_tmp_files_are_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    Repo::init(&root).unwrap();

    let tmp = root.join(".volt/tmp");
    fs::write(tmp.join("crash.tmp"), b"partial add").unwrap();
    fs::create_dir_all(tmp.join("nested")).unwrap();
    fs::write(tmp.join("nested/orphan.tmp"), b"orphan").unwrap();

    let mut repo = Repo::discover(&root).unwrap();
    let status = repo.status().unwrap();
    assert!(status.untracked.is_empty());
    assert!(status.is_clean());

    let added = repo.add_all().unwrap();
    assert_eq!(added.files, 0);
    assert!(repo.doctor().unwrap().is_ok());
    assert!(repo.status().unwrap().is_clean());
}

#[test]
fn add_repairs_missing_and_corrupt_loose_chunks() {
    use volt::store::chunks::ChunkStore;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    repo.config.chunking.min_size = 64 * 1024;
    repo.config.chunking.avg_size = 128 * 1024;
    repo.config.chunking.max_size = 256 * 1024;

    let payload = pseudo_random(768 * 1024);
    let file = root.join("data.bin");
    fs::write(&file, &payload).unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();

    let hashes: Vec<volt::hash::Hash> = {
        let db = rusqlite::Connection::open(root.join(".volt/meta.sqlite3")).unwrap();
        let mut statement = db
            .prepare("SELECT chunk_hash FROM file_chunks ORDER BY ordinal LIMIT 2")
            .unwrap();
        let rows = statement
            .query_map([], |row| row.get::<_, Vec<u8>>(0))
            .unwrap()
            .map(|row| row.unwrap())
            .collect::<Vec<_>>();
        assert_eq!(rows.len(), 2);
        rows.into_iter()
            .map(|bytes| bytes.as_slice().try_into().unwrap())
            .collect()
    };
    let store = ChunkStore::new(&root.join(".volt"), repo.config.compression.level);
    assert!(store.path(&hashes[0]).exists());
    fs::write(store.path(&hashes[0]), b"not a zstd frame").unwrap();
    fs::remove_file(store.path(&hashes[1])).unwrap();

    let before = repo.doctor().unwrap();
    assert_eq!(before.corrupt, 1);
    assert_eq!(before.missing, 1);

    let healed = repo.add(std::slice::from_ref(&file)).unwrap();
    assert_eq!(healed.healed_chunks, 2);
    assert_eq!(healed.new_chunks, 0);
    assert!(repo.doctor().unwrap().is_ok());
    assert!(store.path(&hashes[0]).exists());
    assert!(store.path(&hashes[1]).exists());

    fs::remove_file(&file).unwrap();
    repo.restore("HEAD", &["data.bin".to_string()], true)
        .unwrap();
    assert_eq!(fs::read(&file).unwrap(), payload);
    assert!(repo.status().unwrap().is_clean());
}

#[test]
fn add_repairs_a_corrupt_pack_and_restore_uses_healed_chunks() {
    use volt::store::packs::PackStore;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    repo.config.chunking.min_size = 64 * 1024;
    repo.config.chunking.avg_size = 128 * 1024;
    repo.config.chunking.max_size = 256 * 1024;

    let payload = pseudo_random(1024 * 1024);
    let file = root.join("data.bin");
    fs::write(&file, &payload).unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();
    let packed = repo.gc().unwrap();
    assert!(packed.chunks > 0);

    let pack_id: volt::hash::Hash = {
        let db = rusqlite::Connection::open(root.join(".volt/meta.sqlite3")).unwrap();
        let bytes: Vec<u8> = db
            .query_row("SELECT pack_id FROM pack_chunks LIMIT 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        bytes.as_slice().try_into().unwrap()
    };
    let pack_path = PackStore::new(&root.join(".volt")).path(&pack_id);
    assert!(pack_path.exists());
    fs::write(&pack_path, b"torn pack").unwrap();

    let before = repo.doctor().unwrap();
    assert!(!before.is_ok());
    assert!(before.corrupt > 0, "damaged pack must be diagnosed");

    let healed = repo.add(std::slice::from_ref(&file)).unwrap();
    assert_eq!(healed.healed_chunks, packed.chunks);
    assert!(repo.doctor().unwrap().is_ok());

    let db = rusqlite::Connection::open(root.join(".volt/meta.sqlite3")).unwrap();
    let links: i64 = db
        .query_row("SELECT COUNT(*) FROM pack_chunks", [], |row| row.get(0))
        .unwrap();
    assert_eq!(links, 0, "stale pack index entries must be cleared");

    fs::remove_file(&file).unwrap();
    repo.restore("HEAD", &[], true).unwrap();
    assert_eq!(fs::read(&file).unwrap(), payload);
}

#[test]
fn add_rebuilds_a_corrupt_vcdiff_cache() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();
    repo.config.chunking.min_size = 64 * 1024;
    repo.config.chunking.avg_size = 128 * 1024;
    repo.config.chunking.max_size = 256 * 1024;

    let base_data = pseudo_random(1024 * 1024);
    let base = root.join("base.bin");
    let target = root.join("target.bin");
    fs::write(&base, &base_data).unwrap();
    repo.add(std::slice::from_ref(&base)).unwrap();
    repo.commit("base").unwrap();

    let mut target_data = base_data.clone();
    target_data.splice(512 * 1024..512 * 1024 + 64, b"delta cache".iter().copied());
    fs::write(&target, &target_data).unwrap();
    assert_eq!(
        repo.add(std::slice::from_ref(&target))
            .unwrap()
            .deltas_created,
        1
    );

    let target_id: volt::hash::Hash = repo
        .list_entries()
        .unwrap()
        .into_iter()
        .find(|entry| entry.path == "target.bin")
        .unwrap()
        .file_id
        .unwrap()
        .as_slice()
        .try_into()
        .unwrap();
    let base_id: volt::hash::Hash = repo
        .list_entries()
        .unwrap()
        .into_iter()
        .find(|entry| entry.path == "base.bin")
        .unwrap()
        .file_id
        .unwrap()
        .as_slice()
        .try_into()
        .unwrap();
    let delta_path = repo.deltas().path(&base_id, &target_id);
    let mut broken = fs::read(&delta_path).unwrap();
    broken[0] ^= 0xFF;
    fs::write(&delta_path, &broken).unwrap();

    let rebuilt = repo.add(std::slice::from_ref(&target)).unwrap();
    assert_eq!(rebuilt.deltas_created, 1);
    assert_eq!(rebuilt.deltas_reused, 0);
    let fresh = fs::read(&delta_path).unwrap();
    assert_ne!(fresh, broken);
    assert_eq!(volt::delta::apply(&base_data, &fresh).unwrap(), target_data);
    assert!(repo.doctor().unwrap().is_ok());
}

#[test]
fn merge_state_survives_repo_discover() {
    use std::path::PathBuf;
    use volt::repo::{MergeOutcome, ResolveSide};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let file = root.join("a.txt");
    let mut repo = Repo::init(&root).unwrap();

    fs::write(&file, "base").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();

    repo.create_branch("feature").unwrap();
    repo.checkout("feature").unwrap();
    fs::write(&file, "theirs").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("theirs").unwrap();

    repo.checkout("main").unwrap();
    fs::write(&file, "ours").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("ours").unwrap();
    assert_eq!(
        repo.merge("feature", None).unwrap().outcome,
        MergeOutcome::Conflicts
    );
    assert_eq!(repo.write_merge_stages().unwrap(), 3);

    // A fresh Repo sees the SQL merge state, not just this instance's memory.
    let mut repo = Repo::discover(&root).unwrap();
    assert_eq!(repo.conflicts().unwrap().len(), 1);
    assert_eq!(repo.status().unwrap().conflicts.len(), 1);
    assert_eq!(repo.write_merge_stages().unwrap(), 3);
    assert!(root.join(".volt/conflicts/a.txt.base").exists());

    let resolved = repo
        .resolve(ResolveSide::Ours, &[PathBuf::from("a.txt")])
        .unwrap();
    assert_eq!(resolved.resolved, 1);
    assert_eq!(repo.merge_continue(None).unwrap().parents.len(), 2);
    assert!(repo.status().unwrap().is_clean());
    assert!(!root.join(".volt/conflicts").exists());
}

#[test]
fn bundle_roundtrip_preserves_history_refs_and_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();

    let file = root.join("data.bin");
    fs::write(&file, pseudo_random(256 * 1024)).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o751)).unwrap();
    }
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();
    repo.create_branch("feature").unwrap();

    repo.checkout("feature").unwrap();
    fs::write(&file, pseudo_random(128 * 1024)).unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("feature").unwrap();
    repo.checkout("main").unwrap();
    // Include packed chunks in the roundtrip, not only loose objects.
    repo.gc().unwrap();
    assert!(repo.doctor().unwrap().is_ok());

    let bundle = dir.path().join("repo.volt");
    let written = repo.bundle_create(&bundle).unwrap();
    assert!(written.entries >= 4);
    assert_eq!(
        Repo::bundle_verify(&bundle).unwrap().entries,
        written.entries
    );

    let imported_root = dir.path().join("imported");
    assert_eq!(
        Repo::bundle_import(&bundle, &imported_root)
            .unwrap()
            .entries,
        written.entries
    );
    let mut imported = Repo::discover(&imported_root).unwrap();
    assert!(fs::read_dir(imported_root.join(".volt/objects/packs"))
        .unwrap()
        .next()
        .is_some());

    assert_eq!(repo.log().unwrap(), imported.log().unwrap());
    assert_eq!(
        repo.list_entries().unwrap(),
        imported.list_entries().unwrap()
    );
    assert_eq!(
        fs::read(root.join(".volt/HEAD")).unwrap(),
        fs::read(imported_root.join(".volt/HEAD")).unwrap()
    );
    let read_refs = |worktree: &std::path::Path| {
        let db = rusqlite::Connection::open(worktree.join(".volt/meta.sqlite3")).unwrap();
        let mut statement = db
            .prepare("SELECT name, commit_id FROM refs ORDER BY name")
            .unwrap();
        statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    };
    assert_eq!(read_refs(&root), read_refs(&imported_root));
    assert!(imported.doctor().unwrap().is_ok());

    imported.restore("HEAD", &[], true).unwrap();
    assert!(imported.status().unwrap().is_clean());
}

#[test]
fn bundle_verify_detects_truncation_tampering_and_garbage() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let repo = Repo::init(&root).unwrap();
    let bundle = dir.path().join("repo.volt");
    repo.bundle_create(&bundle).unwrap();

    let valid = fs::read(&bundle).unwrap();
    assert!(Repo::bundle_verify(&bundle).is_ok());

    let truncated = dir.path().join("truncated.volt");
    fs::write(&truncated, &valid[..valid.len() - 1]).unwrap();
    assert!(Repo::bundle_verify(&truncated).is_err());

    let mut damaged = valid.clone();
    let index = damaged.iter().position(|byte| *byte == b'C').unwrap();
    damaged[index] ^= 0xFF;
    let tampered = dir.path().join("tampered.volt");
    fs::write(&tampered, &damaged).unwrap();
    assert!(Repo::bundle_verify(&tampered).is_err());

    let garbage = dir.path().join("garbage.volt");
    fs::write(&garbage, b"not a bundle").unwrap();
    assert!(Repo::bundle_verify(&garbage).is_err());
}

#[test]
fn bundle_import_excludes_merge_state_and_refuses_existing_destination() {
    use volt::repo::MergeOutcome;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let file = root.join("a.txt");
    let mut repo = Repo::init(&root).unwrap();

    fs::write(&file, "base").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();
    repo.create_branch("feature").unwrap();
    repo.checkout("feature").unwrap();
    fs::write(&file, "theirs").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("theirs").unwrap();
    repo.checkout("main").unwrap();
    fs::write(&file, "ours").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("ours").unwrap();
    assert_eq!(
        repo.merge("feature", None).unwrap().outcome,
        MergeOutcome::Conflicts
    );
    assert_eq!(repo.conflicts().unwrap().len(), 1);

    let bundle = dir.path().join("repo.volt");
    repo.bundle_create(&bundle).unwrap();
    let imported_root = dir.path().join("imported");
    Repo::bundle_import(&bundle, &imported_root).unwrap();

    let imported = Repo::discover(&imported_root).unwrap();
    assert!(imported.conflicts().unwrap().is_empty());
    assert!(imported.status().unwrap().conflicts.is_empty());
    assert!(!imported_root.join(".volt/conflicts/a.txt.base").exists());

    fs::create_dir_all(&imported_root).unwrap();
    assert!(Repo::bundle_import(&bundle, &imported_root).is_err());
}

#[test]
fn bundle_v2_incremental_skips_base_objects_and_chain_verifies() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let file = root.join("data.bin");
    let mut repo = Repo::init(&root).unwrap();

    fs::write(&file, pseudo_random(256 * 1024)).unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();

    let root_bundle = dir.path().join("root.volt");
    let full = repo.bundle_create(&root_bundle).unwrap();
    assert_eq!(full.skipped, 0);
    assert_eq!(full.base, None);

    let mut changed = pseudo_random(256 * 1024);
    changed[0] ^= 0xFF;
    fs::write(&file, changed).unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("next").unwrap();

    let delta_bundle = dir.path().join("delta.volt");
    let delta = repo
        .bundle_create_with_base(&delta_bundle, std::slice::from_ref(&root_bundle))
        .unwrap();
    assert!(
        delta.skipped > 0,
        "base chunks should be omitted: {delta:?}"
    );
    assert!(delta.base.is_some());

    let chain = Repo::bundle_verify_chain(&[root_bundle.clone(), delta_bundle.clone()]).unwrap();
    assert_eq!(chain.entries, full.entries + delta.entries);
    assert_eq!(chain.manifest, delta.manifest);
    assert_eq!(chain.base, delta.base);

    let alien = dir.path().join("alien.volt");
    fs::write(&file, pseudo_random(256 * 1024)).unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("alien").unwrap();
    repo.bundle_create(&alien).unwrap();
    assert!(Repo::bundle_verify_chain(&[root_bundle, alien]).is_err());
}

#[test]
fn bundle_chain_import_restores_final_state() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let file = root.join("data.bin");
    let mut repo = Repo::init(&root).unwrap();

    fs::write(&file, pseudo_random(256 * 1024)).unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();

    let root_bundle = dir.path().join("root.volt");
    repo.bundle_create(&root_bundle).unwrap();

    let mut changed = pseudo_random(256 * 1024);
    changed[0] ^= 0xFF;
    fs::write(&file, changed).unwrap();
    fs::write(root.join("extra.txt"), "extra metadata").unwrap();
    repo.add(&[file.clone(), root.join("extra.txt")]).unwrap();
    repo.commit("next").unwrap();

    let expected_log = repo.log().unwrap();
    let expected_entries = repo.list_entries().unwrap();

    let delta_bundle = dir.path().join("delta.volt");
    let delta = repo
        .bundle_create_with_base(&delta_bundle, std::slice::from_ref(&root_bundle))
        .unwrap();
    assert!(delta.skipped > 0);

    let imported_root = dir.path().join("imported");
    let report = Repo::bundle_import_chain(&[root_bundle, delta_bundle], &imported_root).unwrap();
    assert_eq!(report.manifest, delta.manifest);

    let mut imported = Repo::discover(&imported_root).unwrap();
    assert_eq!(imported.log().unwrap(), expected_log);
    assert_eq!(imported.list_entries().unwrap(), expected_entries);
    assert!(imported.doctor().unwrap().is_ok());

    imported.restore("HEAD", &[], true).unwrap();
    assert!(imported.status().unwrap().is_clean());
    assert_eq!(
        fs::read(imported_root.join("extra.txt")).unwrap(),
        b"extra metadata"
    );
}

#[test]
fn bundle_overlay_rejects_mismatched_existing_object() {
    use std::collections::BTreeSet;
    use std::path::Path;

    use volt::store::bundle::{extract_with_mode, ExtractMode};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let file = root.join("data.bin");
    let mut repo = Repo::init(&root).unwrap();

    fs::write(&file, pseudo_random(256 * 1024)).unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();
    let root_bundle = dir.path().join("root.volt");
    repo.bundle_create(&root_bundle).unwrap();

    let mut changed = pseudo_random(256 * 1024);
    changed[0] ^= 0xFF;
    fs::write(&file, changed).unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("next").unwrap();
    let delta_bundle = dir.path().join("delta.volt");
    repo.bundle_create_with_base(&delta_bundle, std::slice::from_ref(&root_bundle))
        .unwrap();

    let collect = |worktree: &Path| {
        let volt = worktree.join(".volt");
        let mut stack = vec![volt.clone()];
        let mut files = BTreeSet::new();
        while let Some(directory) = stack.pop() {
            for entry in fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    let relative = path
                        .strip_prefix(&volt)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    if relative.starts_with("objects/") {
                        files.insert(relative);
                    }
                }
            }
        }
        files
    };

    let root_import = dir.path().join("root-import");
    Repo::bundle_import(&root_bundle, &root_import).unwrap();
    let chain_import = dir.path().join("chain-import");
    Repo::bundle_import_chain(&[root_bundle, delta_bundle.clone()], &chain_import).unwrap();

    let added = collect(&chain_import)
        .difference(&collect(&root_import))
        .next()
        .expect("incremental bundle must add at least one object")
        .clone();
    let source = chain_import.join(".volt").join(&added);
    let damaged = root_import.join(".volt").join(&added);
    fs::create_dir_all(damaged.parent().unwrap()).unwrap();
    let mut bytes = fs::read(&source).unwrap();
    bytes[0] ^= 0xFF;
    fs::write(&damaged, bytes).unwrap();

    assert!(extract_with_mode(&delta_bundle, &root_import, ExtractMode::Overlay).is_err());
}

#[test]
fn bundle_encryption_roundtrip_rejects_wrong_passphrase() {
    use volt::store::encrypted;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let file = root.join("data.bin");
    let mut repo = Repo::init(&root).unwrap();

    fs::write(&file, pseudo_random(128 * 1024)).unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();
    let expected_log = repo.log().unwrap();

    let bundle = dir.path().join("encrypted.volt");
    let written = repo
        .bundle_create_with_secret(&bundle, &[], Some("correct horse battery"))
        .unwrap();
    assert!(encrypted::is_encrypted(&bundle).unwrap());
    assert_eq!(
        Repo::bundle_verify_with_secret(&bundle, Some("correct horse battery"))
            .unwrap()
            .entries,
        written.entries
    );
    assert!(Repo::bundle_verify(&bundle).is_err());
    assert!(Repo::bundle_verify_with_secret(&bundle, Some("wrong horse")).is_err());

    let imported_root = dir.path().join("imported");
    Repo::bundle_import_chain_with_secret(
        std::slice::from_ref(&bundle),
        &imported_root,
        Some("correct horse battery"),
    )
    .unwrap();
    let mut imported = Repo::discover(&imported_root).unwrap();
    assert_eq!(imported.log().unwrap(), expected_log);
    assert!(imported.doctor().unwrap().is_ok());
    imported.restore("HEAD", &[], true).unwrap();
    assert!(imported.status().unwrap().is_clean());
}

#[test]
fn encrypted_bundle_chain_create_verify_import() {
    use volt::store::encrypted;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let file = root.join("data.bin");
    let mut repo = Repo::init(&root).unwrap();

    fs::write(&file, pseudo_random(256 * 1024)).unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();

    let root_bundle = dir.path().join("root.volt");
    repo.bundle_create_with_secret(&root_bundle, &[], Some("chain secret"))
        .unwrap();
    assert!(encrypted::is_encrypted(&root_bundle).unwrap());

    let mut changed = pseudo_random(256 * 1024);
    changed[0] ^= 0xFF;
    fs::write(&file, changed).unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("next").unwrap();
    let expected_log = repo.log().unwrap();

    let delta_bundle = dir.path().join("delta.volt");
    let delta = repo
        .bundle_create_with_secret(
            &delta_bundle,
            std::slice::from_ref(&root_bundle),
            Some("chain secret"),
        )
        .unwrap();
    assert!(delta.skipped > 0);
    assert!(encrypted::is_encrypted(&delta_bundle).unwrap());

    let chain = Repo::bundle_verify_chain_with_secret(
        &[root_bundle.clone(), delta_bundle.clone()],
        Some("chain secret"),
    )
    .unwrap();
    assert_eq!(chain.manifest, delta.manifest);
    assert!(Repo::bundle_verify_chain_with_secret(
        &[root_bundle.clone(), delta_bundle.clone()],
        Some("wrong secret")
    )
    .is_err());

    let imported_root = dir.path().join("chain-import");
    Repo::bundle_import_chain_with_secret(
        &[root_bundle, delta_bundle.clone()],
        &imported_root,
        Some("chain secret"),
    )
    .unwrap();
    let mut imported = Repo::discover(&imported_root).unwrap();
    assert_eq!(imported.log().unwrap(), expected_log);
    assert!(imported.doctor().unwrap().is_ok());
    imported.restore("HEAD", &[], true).unwrap();
    assert!(imported.status().unwrap().is_clean());

    let mut bytes = fs::read(&delta_bundle).unwrap();
    let index = bytes.len() - 1;
    bytes[index] ^= 0xFF;
    let tampered = dir.path().join("tampered.volt");
    fs::write(&tampered, bytes).unwrap();
    assert!(Repo::bundle_verify_with_secret(&tampered, Some("chain secret")).is_err());
}

#[test]
fn registry_add_pick_and_import_chain() {
    use volt::store::registry;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let file = root.join("data.bin");
    let mut repo = Repo::init(&root).unwrap();

    fs::write(&file, pseudo_random(256 * 1024)).unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("base").unwrap();
    let root_bundle = dir.path().join("root.volt");
    repo.bundle_create(&root_bundle).unwrap();

    let mut changed = pseudo_random(256 * 1024);
    changed[0] ^= 0xFF;
    fs::write(&file, changed).unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    repo.commit("delta").unwrap();
    let delta_bundle = dir.path().join("delta.volt");
    repo.bundle_create_with_base(&delta_bundle, std::slice::from_ref(&root_bundle))
        .unwrap();
    let expected_log = repo.log().unwrap();

    let chain_paths = vec![root_bundle.clone(), delta_bundle.clone()];
    let manifest = hash::to_hex(
        &Repo::bundle_verify_chain_with_secret(&chain_paths, None)
            .unwrap()
            .manifest,
    );
    let registry_path = dir.path().join("bundles.toml");
    let sources = chain_paths
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    let entry = registry::add(
        &registry_path,
        Some("chain".to_string()),
        &sources,
        None,
        None,
    )
    .unwrap();
    assert_eq!(entry.links.len(), 2);
    assert_eq!(entry.manifest(), Some(manifest.as_str()));
    assert!(entry.links[1].base.is_some());

    let listed = registry::list(&registry_path, None).unwrap();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].available);
    assert!(registry::pick(&registry_path, Some("00"), None)
        .unwrap()
        .is_none());

    let picked = registry::pick(&registry_path, Some(&manifest), None)
        .unwrap()
        .expect("registered chain must be available");
    assert_eq!(picked.name, "chain");
    let materialized = registry::materialize_entry(&picked, None).unwrap();
    let destination = dir.path().join("registry-import");
    Repo::bundle_import_chain_with_secret(&materialized.paths, &destination, None).unwrap();

    let mut imported = Repo::discover(&destination).unwrap();
    assert_eq!(imported.log().unwrap(), expected_log);
    assert!(imported.doctor().unwrap().is_ok());
    imported.restore("HEAD", &[], true).unwrap();
    assert!(imported.status().unwrap().is_clean());
}

fn git_mapping_volt_id(
    db_path: &std::path::Path,
    kind: &str,
    sha: &[u8; 20],
    context: &str,
) -> Option<Vec<u8>> {
    let db = rusqlite::Connection::open(db_path).unwrap();
    match db.query_row(
        "SELECT volt_id FROM git_sha_map
         WHERE kind = ?1 AND git_sha = ?2 AND context = ?3",
        rusqlite::params![kind, &sha[..], context],
        |row| row.get::<_, Vec<u8>>(0),
    ) {
        Ok(bytes) => Some(bytes),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(error) => panic!("git mapping query failed: {error}"),
    }
}

#[test]
fn git_export_creates_objects_refs_and_mappings() {
    use volt::git::{to_hex, GitRepo};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();

    fs::write(root.join("data.bin"), b"base payload").unwrap();
    fs::create_dir(root.join("nested")).unwrap();
    fs::write(root.join("nested/inner.txt"), b"nested payload").unwrap();
    repo.add_all().unwrap();
    let base = repo.commit("base").unwrap().id;

    fs::write(root.join("data.bin"), b"changed payload").unwrap();
    repo.add_all().unwrap();
    let head = repo.commit("change").unwrap().id;

    let destination = dir.path().join("export.git");
    let summary = repo
        .git_export(
            &destination,
            "HEAD",
            Some("bridge"),
            Some("volt@example.test"),
        )
        .unwrap();
    assert_eq!(summary.commits, 2);
    assert_eq!(summary.volt_commit, head);
    assert_eq!(summary.branch, "bridge");
    assert_ne!(base, head);

    let git = GitRepo::open(&destination).unwrap();
    assert_eq!(git.resolve_ref("HEAD").unwrap(), summary.git_sha);
    let ref_text = fs::read_to_string(destination.join("refs/heads/bridge")).unwrap();
    assert_eq!(ref_text.trim(), to_hex(&summary.git_sha));

    let commit = git.read_commit(&summary.git_sha).unwrap();
    assert_eq!(commit.message, "change\n");
    assert_eq!(commit.parents.len(), 1);
    assert_eq!(commit.committer.email, "volt@example.test");
    let entries = git.read_tree(&commit.tree).unwrap();
    let blob = entries
        .iter()
        .find(|entry| entry.name == "data.bin")
        .expect("exported blob")
        .sha;
    let mut bytes = Vec::new();
    let length = git.copy_blob_to(&blob, &mut bytes).unwrap();
    assert_eq!(length, bytes.len() as u64);
    assert_eq!(bytes, b"changed payload");
    assert!(git.object_path(&blob).is_file());

    let db_path = root.join(".volt/meta.sqlite3");
    let db = rusqlite::Connection::open(&db_path).unwrap();
    let commit_rows: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM git_sha_map
             WHERE kind = 'commit' AND context = ''",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(commit_rows, 2);
    let mapped =
        git_mapping_volt_id(&db_path, "commit", &summary.git_sha, "").expect("tip commit mapping");
    assert_eq!(mapped, head);
    assert!(git_mapping_volt_id(&db_path, "blob", &blob, "").is_some());
}

#[test]
fn git_import_restores_metadata_from_notes() {
    use volt::git::{to_hex, GitRepo};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("source");
    let mut repo = Repo::init(&root).unwrap();
    let file = root.join("data.bin");

    fs::write(&file, b"payload for the bridge").unwrap();

    #[cfg(unix)]
    {
        use volt::meta::xattrs;
        let attrs = xattrs::encode(&[(b"user.volt.test".to_vec(), b"drop-me".to_vec())])
            .unwrap()
            .unwrap();
        let _ = xattrs::restore(&file, Some(&attrs), "file");
        std::os::unix::fs::symlink("data.bin", root.join("link")).unwrap();
    }
    #[cfg(windows)]
    volt::meta::xattrs::set_file_attributes(&file, 0x20).unwrap();

    repo.add_all().unwrap();
    let native = repo.commit("lossless base").unwrap().id;
    let source_entries = repo.list_entries().unwrap();
    let exported = repo
        .git_export(&dir.path().join("source.git"), "HEAD", None, None)
        .unwrap();
    assert!(exported.metadata, "export must write bridge notes");

    let source_git = GitRepo::open(&dir.path().join("source.git")).unwrap();
    assert!(source_git.resolve_ref(volt::git_bridge::NOTES_REF).is_ok());

    let destination = dir.path().join("imported");
    let summary = Repo::git_import(
        &dir.path().join("source.git"),
        &destination,
        "HEAD",
        None,
        None,
    )
    .unwrap();
    assert_eq!(summary.commits, 1);
    assert_eq!(summary.git_sha, exported.git_sha);
    assert_eq!(summary.branch, "main");
    assert!(summary.metadata, "import must restore bridge metadata");
    assert_ne!(summary.volt_commit, native, "imported IDs must be fresh");

    let imported = Repo::discover(&destination).unwrap();
    let commits = imported.log().unwrap();
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].id, summary.volt_commit);
    assert_eq!(commits[0].message, "lossless base\n");

    let entries = imported.list_entries().unwrap();
    assert_eq!(
        entries, source_entries,
        "metadata snapshot must survive export and import"
    );
    assert!(entries.iter().any(|entry| entry.path == "data.bin"));
    #[cfg(unix)]
    assert!(entries
        .iter()
        .any(|entry| entry.path == "link" && entry.kind == "symlink"));
    assert!(imported.status().unwrap().is_clean());
    assert!(imported.doctor().unwrap().is_ok());

    let git = GitRepo::open(&dir.path().join("source.git")).unwrap();
    let db_path = destination.join(".volt/meta.sqlite3");
    let mapped =
        git_mapping_volt_id(&db_path, "commit", &summary.git_sha, "").expect("commit SHA mapping");
    assert_eq!(mapped, summary.volt_commit);
    assert!(git_mapping_volt_id(&db_path, "commit", &summary.git_sha, "main").is_some());
    let git_commit = git.read_commit(&summary.git_sha).unwrap();
    let tree = git.read_tree(&git_commit.tree).unwrap();
    let blob = tree
        .iter()
        .find(|entry| entry.name == "data.bin")
        .unwrap()
        .sha;
    assert!(git_mapping_volt_id(&db_path, "blob", &blob, "").is_some());
    assert!(git
        .object_path(&blob)
        .to_string_lossy()
        .contains(&to_hex(&blob)[..2]));
}

#[test]
fn git_export_import_export_keeps_git_sha_stable() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("source");
    let mut repo = Repo::init(&root).unwrap();

    fs::write(root.join("data.bin"), pseudo_random(512 * 1024)).unwrap();
    repo.add_all().unwrap();
    repo.commit("base").unwrap();
    fs::write(root.join("data.bin"), pseudo_random(512 * 1024)).unwrap();
    repo.add_all().unwrap();
    repo.commit("second").unwrap();

    let first_git = dir.path().join("first.git");
    let first = repo
        .git_export(
            &first_git,
            "HEAD",
            Some("bridge"),
            Some("volt@example.test"),
        )
        .unwrap();
    let imported_at = dir.path().join("imported");
    Repo::git_import(&first_git, &imported_at, "HEAD", Some("bridge"), None).unwrap();

    let mut imported = Repo::discover(&imported_at).unwrap();
    assert_eq!(imported.log().unwrap().len(), 2);
    let second_git = dir.path().join("second.git");
    let second = imported
        .git_export(
            &second_git,
            "HEAD",
            Some("bridge"),
            Some("volt@example.test"),
        )
        .unwrap();
    assert_eq!(
        second.git_sha, first.git_sha,
        "Git SHA must survive the round trip"
    );
    assert_eq!(second.commits, first.commits);
}

#[test]
fn git_messages_and_errors_are_bilingual_without_secret_arguments() {
    use clap::Parser;
    use volt::cli::Cli;
    use volt::error::Error;
    use volt::i18n::{format_error, format_hint, t, Key, Locale, Vars};

    let error = Error::Git("damaged object".to_string());
    let en = format_error(&error, Locale::En);
    let ru = format_error(&error, Locale::Ru);
    assert!(en.contains("Git bridge error") && en.contains("damaged object"));
    assert!(ru.contains("ошибка моста Git") && ru.contains("damaged object"));
    assert!(format_hint(&error, Locale::En)
        .unwrap()
        .contains("volt git export"));
    assert!(format_hint(&error, Locale::Ru)
        .unwrap()
        .contains("volt git import"));
    assert!(t(Locale::En, Key::GitLossy, &Vars::new()).contains("uid/gid"));
    assert!(t(Locale::Ru, Key::GitLossy, &Vars::new()).contains("xattrs"));

    assert!(Cli::try_parse_from(["volt", "git", "export", "dest", "--token", "secret"]).is_err());
    assert!(Cli::try_parse_from([
        "volt",
        "git",
        "import",
        "src",
        "dest",
        "--passphrase-env",
        "X"
    ])
    .is_err());
    assert!(Cli::try_parse_from([
        "volt",
        "git",
        "export",
        "dest",
        "--email",
        "volt@example.test"
    ])
    .is_ok());
}

#[test]
fn voltignore_uses_gitignore_syntax_during_add() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();

    fs::write(
        root.join(".voltignore"),
        "*.log\n!*important.log\nbuild/\n/root-only.txt\n",
    )
    .unwrap();
    fs::create_dir_all(root.join("build")).unwrap();
    fs::write(root.join("build/a.bin"), b"cache").unwrap();
    fs::write(root.join("debug.log"), b"noise").unwrap();
    fs::write(root.join("important.log"), b"keep").unwrap();
    fs::write(root.join("root-only.txt"), b"noise").unwrap();
    fs::create_dir_all(root.join("nested")).unwrap();
    fs::write(root.join("nested/root-only.txt"), b"keep").unwrap();

    let added = repo.add(std::slice::from_ref(&root)).unwrap();
    assert!(added.ignored >= 3);

    let paths: Vec<String> = repo
        .list_entries()
        .unwrap()
        .into_iter()
        .map(|entry| entry.path.display())
        .collect();
    assert!(paths.contains(&".voltignore".to_string()));
    assert!(paths.contains(&"important.log".to_string()));
    assert!(paths.contains(&"nested/root-only.txt".to_string()));
    assert!(!paths.contains(&"debug.log".to_string()));
    assert!(!paths.contains(&"build/a.bin".to_string()));
    assert!(!paths.contains(&"root-only.txt".to_string()));

    fs::write(root.join("new-debug.log"), b"noise").unwrap();
    fs::write(root.join("new-important.log"), b"keep").unwrap();
    let status = repo.status().unwrap();
    assert!(!status.untracked.iter().any(|path| path == "new-debug.log"));
    assert!(status
        .untracked
        .iter()
        .any(|path| path == "new-important.log"));
}

#[test]
fn voltignore_prunes_paths_already_in_the_index() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let file = root.join("data.bin");
    let mut repo = Repo::init(&root).unwrap();

    fs::write(&file, b"data").unwrap();
    repo.add(std::slice::from_ref(&file)).unwrap();
    assert!(repo
        .list_entries()
        .unwrap()
        .iter()
        .any(|entry| entry.path == "data.bin"));

    fs::write(root.join(".voltignore"), "data.bin\n").unwrap();
    let explicit = repo.add(std::slice::from_ref(&file)).unwrap();
    assert_eq!(explicit.files, 0);
    assert_eq!(explicit.ignored, 1);
    assert!(repo
        .list_entries()
        .unwrap()
        .iter()
        .any(|entry| entry.path == "data.bin"));

    let all = repo.add_all().unwrap();
    assert!(all.removed >= 1);
    assert!(!repo
        .list_entries()
        .unwrap()
        .iter()
        .any(|entry| entry.path == "data.bin"));
}

#[test]
fn nested_voltignore_can_whitelist_files_but_not_excluded_dirs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let mut repo = Repo::init(&root).unwrap();

    fs::write(root.join(".voltignore"), "*.tmp\nlogs/\n").unwrap();
    fs::create_dir_all(root.join("logs")).unwrap();
    fs::write(root.join("logs/.voltignore"), "!keep.log\n").unwrap();
    fs::write(root.join("logs/keep.log"), b"excluded parent").unwrap();
    fs::create_dir_all(root.join("data")).unwrap();
    fs::write(root.join("data/.voltignore"), "!keep.tmp\n").unwrap();
    fs::write(root.join("data/keep.tmp"), b"whitelisted file").unwrap();

    repo.add(std::slice::from_ref(&root)).unwrap();
    let paths: Vec<String> = repo
        .list_entries()
        .unwrap()
        .into_iter()
        .map(|entry| entry.path.display())
        .collect();
    assert!(paths.contains(&"data/keep.tmp".to_string()));
    assert!(!paths.contains(&"logs/keep.log".to_string()));
}

fn git_file_url(path: &std::path::Path) -> String {
    let path = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        format!("file:///{path}")
    } else {
        format!("file://{path}")
    }
}

#[test]
fn git_import_reads_packed_objects() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("source");
    let mut repo = Repo::init(&root).unwrap();
    fs::write(root.join("data.bin"), b"packed objects").unwrap();
    repo.add(std::slice::from_ref(&root)).unwrap();
    repo.commit("packed source").unwrap();

    let loose = dir.path().join("loose.git");
    repo.git_export(&loose, "HEAD", Some("main"), Some("volt@example.test"))
        .unwrap();

    // file:// with CloneLocal::None forces libgit2 through the protocol path,
    // so the clone contains a packfile instead of loose objects.
    let url = git_file_url(&loose);
    let packed = dir.path().join("packed.git");
    volt::git_protocol::clone_bare(&url, &packed, None).unwrap();
    assert!(fs::read_dir(packed.join("objects/pack"))
        .unwrap()
        .any(|entry| entry
            .unwrap()
            .path()
            .extension()
            .and_then(|ext| ext.to_str())
            == Some("pack")));

    let destination = dir.path().join("imported");
    let summary = Repo::git_import(&packed, &destination, "HEAD", Some("main"), None).unwrap();
    assert_eq!(summary.commits, 1);
    assert_eq!(
        fs::read(destination.join("data.bin")).unwrap(),
        b"packed objects"
    );
}

#[cfg(unix)]
#[test]
fn git_import_preserves_non_utf8_tree_names() {
    use volt::git::{GitRepo, Ident, TreeEntry};

    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("names.git");
    let git = GitRepo::init(&source, "main").unwrap();
    let ident = Ident {
        name: "Volt".to_string(),
        email: "volt@example.test".to_string(),
        timestamp: 1_700_000_000,
    };
    let blob = git.write_bytes("blob", b"bytes\n").unwrap();
    let tree = git
        .write_tree(&[TreeEntry {
            mode: 0o100644,
            name: RawPath::from_bytes(b"caf\xe9.txt".to_vec()).unwrap(),
            sha: blob,
        }])
        .unwrap();
    let commit = git
        .write_commit(&tree, &[], &ident, &ident, "non-utf8 name")
        .unwrap();
    git.set_ref("refs/heads/main", &commit).unwrap();

    let destination = dir.path().join("imported");
    Repo::git_import(&source, &destination, "HEAD", Some("main"), None).unwrap();
    let mut imported = Repo::discover(&destination).unwrap();
    let entries = imported.list_entries().unwrap();
    assert!(
        entries
            .iter()
            .any(|entry| entry.path.as_bytes() == b"caf\xe9.txt"),
        "import lost the raw name: {entries:?}"
    );

    let reexport = dir.path().join("reexport.git");
    imported
        .git_export(&reexport, "HEAD", Some("main"), None)
        .unwrap();
    let roundtrip = GitRepo::open(&reexport).unwrap();
    let head = roundtrip
        .read_commit(&roundtrip.resolve_ref("HEAD").unwrap())
        .unwrap();
    let names = roundtrip.read_tree(&head.tree).unwrap();
    assert_eq!(names.len(), 1);
    assert_eq!(names[0].name.as_bytes(), b"caf\xe9.txt");
}

#[test]
fn git_clone_uses_protocol_and_keeps_full_history() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("source");
    let mut repo = Repo::init(&root).unwrap();
    fs::write(root.join("data.bin"), b"one").unwrap();
    repo.add(std::slice::from_ref(&root)).unwrap();
    repo.commit("first").unwrap();
    fs::write(root.join("data.bin"), b"two").unwrap();
    repo.add(std::slice::from_ref(&root)).unwrap();
    repo.commit("second").unwrap();
    let source_entries = repo.list_entries().unwrap();

    let source = dir.path().join("source.git");
    repo.git_export(&source, "HEAD", Some("main"), Some("volt@example.test"))
        .unwrap();
    let url = git_file_url(&source);

    let bare = dir.path().join("cloned.git");
    volt::git_protocol::clone_bare(&url, &bare, None).unwrap();
    let destination = dir.path().join("cloned");
    let summary = Repo::git_import(&bare, &destination, "HEAD", Some("main"), None).unwrap();
    assert!(summary.metadata, "clone must fetch refs/notes/volt");

    let cloned = Repo::discover(&destination).unwrap();
    assert_eq!(cloned.log().unwrap().len(), 2);
    assert_eq!(fs::read(destination.join("data.bin")).unwrap(), b"two");
    assert_eq!(cloned.list_entries().unwrap(), source_entries);
}

#[test]
fn git_push_pushes_exported_history_to_local_remote() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("source");
    let mut repo = Repo::init(&root).unwrap();
    fs::write(root.join("data.bin"), b"pushed").unwrap();
    repo.add(std::slice::from_ref(&root)).unwrap();
    repo.commit("push me").unwrap();

    let source = dir.path().join("source.git");
    let summary = repo
        .git_export(&source, "HEAD", Some("main"), Some("volt@example.test"))
        .unwrap();
    assert_eq!(summary.commits, 1);

    let remote = dir.path().join("remote.git");
    let bare = git2::Repository::init_bare(&remote).unwrap();
    bare.set_head("refs/heads/main").unwrap();
    drop(bare);

    volt::git_protocol::push(&source, remote.to_str().unwrap(), "main", None, false).unwrap();

    let pushed = git2::Repository::open(&remote).unwrap();
    let reference = pushed.find_reference("refs/heads/main").unwrap();
    assert_eq!(
        reference.target(),
        Some(git2::Oid::from_bytes(&summary.git_sha).unwrap())
    );
    assert!(pushed.find_reference(volt::git_bridge::NOTES_REF).is_ok());
}

#[test]
fn git_push_force_replaces_unrelated_remote_history() {
    let dir = tempfile::tempdir().unwrap();

    let first_root = dir.path().join("first");
    let mut first = Repo::init(&first_root).unwrap();
    fs::write(first_root.join("data.bin"), b"first").unwrap();
    first.add(std::slice::from_ref(&first_root)).unwrap();
    first.commit("first").unwrap();
    let first_git = dir.path().join("first.git");
    first
        .git_export(&first_git, "HEAD", Some("main"), Some("volt@example.test"))
        .unwrap();

    let remote = dir.path().join("remote.git");
    let bare = git2::Repository::init_bare(&remote).unwrap();
    bare.set_head("refs/heads/main").unwrap();
    drop(bare);
    volt::git_protocol::push(&first_git, remote.to_str().unwrap(), "main", None, false).unwrap();

    let second_root = dir.path().join("second");
    let mut second = Repo::init(&second_root).unwrap();
    fs::write(second_root.join("data.bin"), b"second").unwrap();
    second.add(std::slice::from_ref(&second_root)).unwrap();
    second.commit("second").unwrap();
    let second_git = dir.path().join("second.git");
    let second_summary = second
        .git_export(&second_git, "HEAD", Some("main"), Some("volt@example.test"))
        .unwrap();

    assert!(
        volt::git_protocol::push(&second_git, remote.to_str().unwrap(), "main", None, false)
            .is_err()
    );
    volt::git_protocol::push(&second_git, remote.to_str().unwrap(), "main", None, true).unwrap();

    let pushed = git2::Repository::open(&remote).unwrap();
    let reference = pushed.find_reference("refs/heads/main").unwrap();
    assert_eq!(
        reference.target(),
        Some(git2::Oid::from_bytes(&second_summary.git_sha).unwrap())
    );
    assert!(pushed.find_reference(volt::git_bridge::NOTES_REF).is_ok());
}

#[test]
fn git_tags_roundtrip_annotated_and_lightweight() {
    use volt::git::{GitRepo, Ident};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("source");
    let mut repo = Repo::init(&root).unwrap();
    fs::write(root.join("data.bin"), b"tagged").unwrap();
    repo.add(std::slice::from_ref(&root)).unwrap();
    repo.commit("tag me").unwrap();

    let source = dir.path().join("source.git");
    let exported = repo
        .git_export(&source, "HEAD", Some("main"), Some("volt@example.test"))
        .unwrap();
    assert_eq!(exported.tags, 0);

    let git = GitRepo::open(&source).unwrap();
    let tagger = Ident {
        name: "Tagger".to_string(),
        email: "tagger@example.test".to_string(),
        timestamp: 1_700_000_000,
    };
    let annotated = git
        .write_tag(
            &exported.git_sha,
            "commit",
            "v1.0.0",
            Some(&tagger),
            "release 1.0.0\n",
        )
        .unwrap();
    git.set_ref("refs/tags/v1.0.0", &annotated).unwrap();
    git.set_ref("refs/tags/light", &exported.git_sha).unwrap();
    // Tags pointing at trees or blobs are not representable and must be skipped.
    let tree = git.read_commit(&exported.git_sha).unwrap().tree;
    git.set_ref("refs/tags/tree-only", &tree).unwrap();

    let destination = dir.path().join("imported");
    let summary = Repo::git_import(&source, &destination, "HEAD", Some("main"), None).unwrap();
    assert_eq!(summary.tags, 2);

    let db = rusqlite::Connection::open(destination.join(".volt/meta.sqlite3")).unwrap();
    let (annotated_flag, tagger_name, email, message): (i64, String, String, String) = db
        .query_row(
            "SELECT annotated, tagger_name, tagger_email, message
             FROM git_tags WHERE name = 'refs/tags/v1.0.0'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(annotated_flag, 1);
    assert_eq!(tagger_name, "Tagger");
    assert_eq!(email, "tagger@example.test");
    assert_eq!(message, "release 1.0.0\n");
    let light: i64 = db
        .query_row(
            "SELECT annotated FROM git_tags WHERE name = 'refs/tags/light'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(light, 0);
    let skipped: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM git_tags WHERE name = 'refs/tags/tree-only'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(skipped, 0);

    let mut imported = Repo::discover(&destination).unwrap();
    // A bare tag name resolves to its commit for regular repository commands.
    imported.restore("v1.0.0", &[], true).unwrap();

    let reexport = dir.path().join("reexport.git");
    let again = imported
        .git_export(&reexport, "HEAD", Some("main"), Some("volt@example.test"))
        .unwrap();
    assert_eq!(again.tags, 2);
    let roundtrip = GitRepo::open(&reexport).unwrap();
    let tag_sha = roundtrip.resolve_ref("refs/tags/v1.0.0").unwrap();
    let data = roundtrip.read_tag(&tag_sha).unwrap();
    assert_eq!(data.object, again.git_sha);
    assert_eq!(data.tag, "v1.0.0");
    assert_eq!(data.tagger.as_ref().unwrap().name, "Tagger");
    assert_eq!(data.message, "release 1.0.0\n");
    assert_eq!(
        roundtrip.resolve_ref("refs/tags/light").unwrap(),
        again.git_sha
    );
}

#[test]
fn git_submodule_gitlinks_roundtrip() {
    use volt::git::{GitRepo, Ident, TreeEntry};

    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("submodule.git");
    let git = GitRepo::init(&source, "main").unwrap();
    let ident = Ident {
        name: "Volt".to_string(),
        email: "volt@example.test".to_string(),
        timestamp: 1_700_000_000,
    };
    let readme = git.write_bytes("blob", b"parent\n").unwrap();
    let modules = git
        .write_bytes(
            "blob",
            b"[submodule \"vendor\"]\n\tpath = vendor\n\turl = https://example.test/vendor.git\n",
        )
        .unwrap();
    let inner_blob = git.write_bytes("blob", b"inner\n").unwrap();
    let inner_tree = git
        .write_tree(&[TreeEntry {
            mode: 0o100644,
            name: RawPath::from_text("inner.txt").unwrap(),
            sha: inner_blob,
        }])
        .unwrap();
    let inner_commit = git
        .write_commit(&inner_tree, &[], &ident, &ident, "submodule commit")
        .unwrap();
    let tree = git
        .write_tree(&[
            TreeEntry {
                mode: 0o100644,
                name: RawPath::from_text(".gitmodules").unwrap(),
                sha: modules,
            },
            TreeEntry {
                mode: 0o100644,
                name: RawPath::from_text("README.md").unwrap(),
                sha: readme,
            },
            TreeEntry {
                mode: 0o160000,
                name: RawPath::from_text("vendor").unwrap(),
                sha: inner_commit,
            },
        ])
        .unwrap();
    let commit = git
        .write_commit(&tree, &[], &ident, &ident, "parent commit")
        .unwrap();
    git.set_ref("refs/heads/main", &commit).unwrap();

    let destination = dir.path().join("imported");
    let summary = Repo::git_import(&source, &destination, "HEAD", Some("main"), None).unwrap();
    assert_eq!(summary.files, 2, "the gitlink is not a regular file");
    assert_eq!(summary.dirs, 0);

    let mut imported = Repo::discover(&destination).unwrap();
    let entries = imported.list_entries().unwrap();
    let link = entries.iter().find(|entry| entry.path == "vendor").unwrap();
    assert_eq!(link.kind, "gitlink");
    assert_eq!(link.mode, 0o160000);
    assert_eq!(link.gitlink_sha, Some(inner_commit));
    assert!(destination.join("vendor").is_dir());
    assert!(
        imported.status().unwrap().is_clean(),
        "an imported submodule must not look dirty"
    );

    let exported_path = dir.path().join("reexported.git");
    let reexported = imported
        .git_export(
            &exported_path,
            "HEAD",
            Some("main"),
            Some("volt@example.test"),
        )
        .unwrap();
    assert_eq!(reexported.commits, 1);
    let out = GitRepo::open(&exported_path).unwrap();
    let out_commit = out.read_commit(&reexported.git_sha).unwrap();
    let out_tree = out.read_tree(&out_commit.tree).unwrap();
    let link = out_tree
        .iter()
        .find(|entry| entry.name == "vendor")
        .expect("exported gitlink");
    assert_eq!(link.mode, 0o160000);
    assert_eq!(link.sha, inner_commit);
}

#[test]
fn native_tags_flow_through_git_bridge() {
    use volt::git::GitRepo;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("source");
    let mut repo = Repo::init(&root).unwrap();
    fs::write(root.join("data.bin"), b"native tags").unwrap();
    repo.add(std::slice::from_ref(&root)).unwrap();
    repo.commit("base").unwrap();

    let light = repo.create_tag("v0", "HEAD", None).unwrap();
    assert!(!light.annotated);
    let annotated = repo.create_tag("v1", "HEAD", Some("release 1\n")).unwrap();
    assert!(annotated.annotated);
    assert_eq!(annotated.commit, light.commit);
    assert!(repo.create_tag("v1", "HEAD", None).is_err());
    assert!(repo.create_tag("bad name", "HEAD", None).is_err());
    assert!(repo.create_tag("empty", "HEAD", Some("  ")).is_err());
    assert_eq!(repo.list_tags().unwrap().len(), 2);

    // A tag name resolves to its commit for regular repository commands.
    repo.restore("v1", &[], true).unwrap();

    let source = dir.path().join("source.git");
    let exported = repo
        .git_export(&source, "HEAD", Some("main"), Some("volt@example.test"))
        .unwrap();
    assert_eq!(exported.tags, 2);
    let git = GitRepo::open(&source).unwrap();
    let tag_sha = git.resolve_ref("refs/tags/v1").unwrap();
    let data = git.read_tag(&tag_sha).unwrap();
    assert_eq!(data.tag, "v1");
    assert_eq!(data.object, exported.git_sha);
    assert_eq!(data.message, "release 1\n");
    assert_eq!(
        git.resolve_ref("refs/tags/v0").unwrap(),
        exported.git_sha,
        "lightweight tags point straight at the commit"
    );

    let destination = dir.path().join("imported");
    let summary = Repo::git_import(&source, &destination, "HEAD", Some("main"), None).unwrap();
    assert_eq!(summary.tags, 2);
    let imported = Repo::discover(&destination).unwrap();
    let tags = imported.list_tags().unwrap();
    assert_eq!(tags.len(), 2);
    let v1 = tags.iter().find(|tag| tag.name == "v1").unwrap();
    assert!(v1.annotated);
    assert_eq!(v1.message.as_deref(), Some("release 1\n"));
    assert!(!tags.iter().find(|tag| tag.name == "v0").unwrap().annotated);

    // Deletion removes the local ref and its annotation; export follows.
    repo.delete_tag("v0").unwrap();
    assert_eq!(repo.list_tags().unwrap().len(), 1);
    assert!(repo.delete_tag("v0").is_err());

    let second = dir.path().join("second.git");
    let reexported = repo
        .git_export(&second, "HEAD", Some("main"), Some("volt@example.test"))
        .unwrap();
    assert_eq!(reexported.tags, 1);
    assert!(GitRepo::open(&second)
        .unwrap()
        .resolve_ref("refs/tags/v0")
        .is_err());
    assert!(Repo::discover(&destination)
        .unwrap()
        .restore("v0", &[], true)
        .is_ok());
}

#[test]
fn tag_commands_are_in_cli() {
    use clap::Parser;
    use volt::cli::Cli;

    assert!(Cli::try_parse_from(["volt", "tag"]).is_ok());
    assert!(Cli::try_parse_from(["volt", "tag", "v1"]).is_ok());
    assert!(Cli::try_parse_from(["volt", "tag", "v1", "main"]).is_ok());
    assert!(Cli::try_parse_from(["volt", "tag", "-a", "v1", "-m", "release"]).is_ok());
    assert!(Cli::try_parse_from(["volt", "tag", "-d", "v1"]).is_ok());
    assert!(Cli::try_parse_from(["volt", "tag", "-d", "v1", "main"]).is_err());
    assert!(Cli::try_parse_from(["volt", "tag", "-a", "v1"]).is_err());
}

#[test]
fn git_push_transports_tags() {
    use volt::git::{GitRepo, Ident};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("source");
    let mut repo = Repo::init(&root).unwrap();
    fs::write(root.join("data.bin"), b"pushed tags").unwrap();
    repo.add(std::slice::from_ref(&root)).unwrap();
    repo.commit("push tags").unwrap();

    let source = dir.path().join("source.git");
    let exported = repo
        .git_export(&source, "HEAD", Some("main"), Some("volt@example.test"))
        .unwrap();
    let tagger = Ident {
        name: "Tagger".to_string(),
        email: "tagger@example.test".to_string(),
        timestamp: 1_700_000_000,
    };
    let git = GitRepo::open(&source).unwrap();
    let tag = git
        .write_tag(
            &exported.git_sha,
            "commit",
            "v1.0.0",
            Some(&tagger),
            "release\n",
        )
        .unwrap();
    git.set_ref("refs/tags/v1.0.0", &tag).unwrap();
    git.set_ref("refs/tags/light", &exported.git_sha).unwrap();

    let remote = dir.path().join("remote.git");
    let bare = git2::Repository::init_bare(&remote).unwrap();
    bare.set_head("refs/heads/main").unwrap();
    drop(bare);
    volt::git_protocol::push(&source, remote.to_str().unwrap(), "main", None, false).unwrap();

    let pushed = git2::Repository::open(&remote).unwrap();
    let tag_oid = pushed
        .find_reference("refs/tags/v1.0.0")
        .unwrap()
        .target()
        .unwrap();
    let object = pushed
        .find_object(tag_oid, Some(git2::ObjectType::Tag))
        .unwrap();
    let pushed_tag = object.as_tag().unwrap();
    assert_eq!(pushed_tag.name(), Ok("v1.0.0"));
    assert_eq!(pushed_tag.message(), Ok(Some("release\n")));
    assert!(pushed.find_reference("refs/tags/light").is_ok());

    // Rewriting an existing remote tag needs --force.
    let second = dir.path().join("second.git");
    let exported = repo
        .git_export(&second, "HEAD", Some("main"), Some("volt@example.test"))
        .unwrap();
    let git = GitRepo::open(&second).unwrap();
    let tag = git
        .write_tag(
            &exported.git_sha,
            "commit",
            "v1.0.0",
            Some(&tagger),
            "rewritten\n",
        )
        .unwrap();
    git.set_ref("refs/tags/v1.0.0", &tag).unwrap();
    assert!(
        volt::git_protocol::push(&second, remote.to_str().unwrap(), "main", None, false).is_err()
    );
    volt::git_protocol::push(&second, remote.to_str().unwrap(), "main", None, true).unwrap();
    let reopened = git2::Repository::open(&remote).unwrap();
    let tag_oid = reopened
        .find_reference("refs/tags/v1.0.0")
        .unwrap()
        .target()
        .unwrap();
    let object = reopened
        .find_object(tag_oid, Some(git2::ObjectType::Tag))
        .unwrap();
    assert_eq!(object.as_tag().unwrap().message(), Ok(Some("rewritten\n")));
}

#[test]
fn git_clone_fetches_tags() {
    use volt::git::{GitRepo, Ident};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("source");
    let mut repo = Repo::init(&root).unwrap();
    fs::write(root.join("data.bin"), b"cloned tags").unwrap();
    repo.add(std::slice::from_ref(&root)).unwrap();
    repo.commit("tagged clone").unwrap();

    let source = dir.path().join("source.git");
    let exported = repo
        .git_export(&source, "HEAD", Some("main"), Some("volt@example.test"))
        .unwrap();
    let tagger = Ident {
        name: "Tagger".to_string(),
        email: "tagger@example.test".to_string(),
        timestamp: 1_700_000_000,
    };
    let git = GitRepo::open(&source).unwrap();
    let tag = git
        .write_tag(
            &exported.git_sha,
            "commit",
            "v1.0.0",
            Some(&tagger),
            "release\n",
        )
        .unwrap();
    git.set_ref("refs/tags/v1.0.0", &tag).unwrap();

    let bare = dir.path().join("cloned.git");
    volt::git_protocol::clone_bare(&git_file_url(&source), &bare, None).unwrap();
    assert!(GitRepo::open(&bare)
        .unwrap()
        .resolve_ref("refs/tags/v1.0.0")
        .is_ok());

    let destination = dir.path().join("cloned");
    let summary = Repo::git_import(&bare, &destination, "HEAD", Some("main"), None).unwrap();
    assert_eq!(summary.tags, 1);
    let db = rusqlite::Connection::open(destination.join(".volt/meta.sqlite3")).unwrap();
    let tag_rows: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM git_tags WHERE name = 'refs/tags/v1.0.0'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(tag_rows, 1);
}

#[test]
fn git_protocol_commands_are_in_cli() {
    use clap::Parser;
    use volt::cli::Cli;

    assert!(Cli::try_parse_from(["volt", "git", "clone", "URL", "dest"]).is_ok());
    assert!(Cli::try_parse_from(["volt", "git", "push", "URL"]).is_ok());
    assert!(
        Cli::try_parse_from(["volt", "git", "clone", "URL", "dest", "--reference", "v1"]).is_ok()
    );
    assert!(Cli::try_parse_from(["volt", "git", "push", "URL", "--branch", "main"]).is_ok());
    assert!(Cli::try_parse_from(["volt", "git", "push", "URL", "--force"]).is_ok());
}
