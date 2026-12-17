use openraft::{
    StorageError,
    testing::log::{StoreBuilder, Suite},
    type_config::TypeConfigExt,
};
use tempfile::TempDir;

use super::*;
use crate::{TypeConfig, state_machine::StateMachine};

struct Builder;

impl StoreBuilder<TypeConfig, LogStore, StateMachine, TempDir> for Builder {
    async fn build(&self) -> Result<(TempDir, LogStore, StateMachine), StorageError<TypeConfig>> {
        let dir = TempDir::new().unwrap();
        let log = LogStore::open(&dir.path().join("raft")).unwrap();
        let state = StateMachine::open(&dir.path().join("state")).unwrap();
        Ok((dir, log, state))
    }
}

#[test]
fn passes_openraft_storage_suite() {
    TypeConfig::run(async {
        Suite::test_all(Builder).await.unwrap();
    });
}

#[test]
fn keeps_vote_and_entries_across_a_reopen() {
    TypeConfig::run(async {
        let dir = TempDir::new().unwrap();
        let mut log = LogStore::open(dir.path()).unwrap();
        assert!(log.is_empty());
        let vote = Vote::new(3, 7);
        log.save_vote(&vote).await.unwrap();
        let entry = Entry::new_blank(openraft::testing::log_id::<TypeConfig>(3, 7, 1));
        log.append([entry.clone()], IOFlushed::noop())
            .await
            .unwrap();

        let mut reopened = LogStore::open(dir.path()).unwrap();
        assert!(!reopened.is_empty());
        assert_eq!(reopened.read_vote().await.unwrap(), Some(vote));
        assert_eq!(
            reopened.try_get_log_entries(0..10).await.unwrap(),
            vec![entry]
        );
    });
}
