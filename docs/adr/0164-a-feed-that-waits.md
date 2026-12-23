# 0164. The change feed: polls that read nothing, reads that wait, and restricted users

Status: accepted. Milestones 2, 3 and 5 of ADR 0074; milestone 4 is ADR 0088. Spec §5 and §6.

## Context

Three gaps kept the change feed from being something a follower can lean on:

- `_seq_no` was only stored, so each read decompressed every document of a shard to find those after a position. A poll
  that found one change in a million documents read a million, and the shard's writes waited while it did.
- A follower that wants changes soon had to poll in a loop.
- A user whose roles restrict the index with `dls`, `fls` or `masked_fields` got 403. That is the user a feed for one
  team or one device would run as.

## Decision

- **`_seq_no` is a column too.** New indices store it as a fast field beside the stored value. A read compares the
  column's highest value with the position and skips the whole segment when it is older; in the others it compares
  numbers and opens only the documents it answers. The replica catch-up of ADR 0052 reads the same way.
- **Older indices keep their schema,** as tantivy fixes it per index. Their segments have no column, so their stored
  documents are read, but each segment's highest `_seq_no` is kept in memory: a segment read once and found older than
  the position is not read again. `_reindex` or a rollover gives the column. A merged segment with the column for only
  some documents counts as one without.
- **`wait_for_changes=true&timeout=30s`** holds a read that found nothing until there is a change, then answers it, or
  after `timeout` answers no changes and `next`. `timeout` is at most `5m`; alone it is a 400, since it would do
  nothing. The node looks again every 200 ms: a refresh makes changes visible once a second by default, and a look at
  a shard with nothing new compares two numbers. A signal from the refresh would save those looks, and need one
  across nodes for the shards elsewhere.
- **Restricted users read what their roles leave.** `fls` and masks apply to each `_source`, as in a search. With a
  `dls` query, a change to a document the query does not match is hidden: it is left out of `changes` and counted in
  `hidden`, which the answer then always has.
- **A delete is hidden from a `dls` user as well.** The shard keeps a delete's `_id`, not the document, so nothing
  tells whether the user ever saw it, and an `_id` can be a secret of its own (an e-mail address, a patient number).
  The same holds for a document that moved out of the user's view. A follower that sees `hidden` above 0 asks `_mget`
  for the ids it holds: those that come back `found: false` are gone for it.
- **The query runs on the snapshot the feed read,** under the same lock. Asked separately, a document could change in
  between, and the feed would show an old source because of a new one.
- **Hidden changes take up room in a page** and move `next`, so a read of `size=1000` may answer fewer than 1000
  changes and still not be the last.
- **In a cluster** a restricted user's read goes to `/_cluster_internal/feed_as` with the user's identity, and the node
  with the shard applies the roles, as for searches (ADR 0040). An older node answers 404, so the read fails rather
  than run without the restrictions.
- **Forwarding rules and follower indices still refuse such users** (ADR 0087, 0129): a copy that misses deletes is not
  a copy.

## Alternatives

- **Sending hidden changes as `delete` with their `_id`.** A follower would need no second request, but every `_id` of
  the index would reach a user who may see a few.
- **A keyed hash of the `_id`** in place of it. It hides ids, but each follower would have to store hashes, and the key
  would be one more secret to keep on every node.

## Consequences

- Measured on 1,000,000 log lines in one shard, on 4 cores at 2.1 GHz: a read that finds one change took 34 s and takes
  0.8 ms. The column adds 0.5 MB to 171.9 MB.
- `hidden` tells a restricted user how many changes there were to documents out of view. The gaps between `_seq_no`s
  told that already.
- A role taken from a user applies from the next request, so a waiting read may run up to 5 minutes on the old one.
- A document that enters the user's view because the role or `${user.*}` changed, not the document, is not in the
  feed: start again from 0 after such a change.
- A graceful shutdown waits up to 5 seconds for requests, waiting reads included, then closes them. The follower reads
  again with the same `since`.
