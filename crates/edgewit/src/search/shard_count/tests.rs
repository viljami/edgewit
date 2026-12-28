use super::within;

#[test]
fn a_search_reads_as_many_shards_as_the_limit() {
    assert!(within(0, 1).is_ok());
    assert!(within(3, 3).is_ok());
    assert_eq!(
        within(3, 2).unwrap_err().reason,
        "Trying to query 3 shards, which is over the limit of 2. This limit exists because querying many shards at the \
         same time can make the job of the coordinating node very CPU and/or memory intensive. It is usually a better \
         idea to have a smaller number of larger shards. Update [action.search.shard_count.limit] to a greater value if \
         you really want to query that many shards at the same time."
    );
}
