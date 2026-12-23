use serde_json::json;
use tempfile::TempDir;

use super::*;

/// Repositories with the system repository `segs` in `dir/repo/segs`.
fn repositories(dir: &TempDir) -> Repositories {
    let repositories = Repositories::new(dir.path());
    repositories.allow(vec![dir.path().join("repo")]);
    let segs = json!({"type": "fs", "settings": {"location": "segs"}});
    let segs: Repository = serde_json::from_value(segs).unwrap();
    let system = BTreeMap::from([("segs".to_owned(), segs)]);
    repositories.set_system(system).unwrap();
    repositories
}

#[test]
fn a_system_repository_is_listed_and_not_written_to_the_registry() {
    let dir = TempDir::new().unwrap();
    let repositories = repositories(&dir);
    assert!(dir.path().join("repo/segs").is_dir());
    assert!(repositories.get("segs").is_ok());
    let own = json!({"type": "fs", "settings": {"location": "own"}});
    repositories.put("own", &own).unwrap();
    let names: Vec<String> = repositories.all().unwrap().into_keys().collect();
    assert_eq!(names, ["own", "segs"]);
    let after = Repositories::new(dir.path());
    let names: Vec<String> = after.all().unwrap().into_keys().collect();
    assert_eq!(
        names,
        ["own"],
        "a node without the attributes has it no more"
    );
}

/// As OpenSearch 3.10.1 refuses it.
#[test]
fn a_system_repository_does_not_change() {
    let dir = TempDir::new().unwrap();
    let repositories = repositories(&dir);
    let same = json!({"type": "fs", "settings": {"location": "segs"}});
    repositories.put("segs", &same).unwrap();
    let moved = json!({"type": "fs", "settings": {"location": "other"}});
    assert_eq!(
        repositories.put("segs", &moved).unwrap_err().reason,
        "[segs] trying to modify an unmodifiable attribute location of system repository from current value [segs] to \
         new value [other]"
    );
    for names in ["segs", "*"] {
        let refused = repositories.delete(names).unwrap_err();
        assert_eq!(refused.kind, crate::error::ErrorKind::RepositoryException);
        assert_eq!(refused.reason, "[segs] cannot delete a system repository");
    }
    assert!(repositories.get("segs").is_ok());
}
