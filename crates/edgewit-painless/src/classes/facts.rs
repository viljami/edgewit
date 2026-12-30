//! What OpenSearch shows a script that weighs words, chooses among the words of a text, or among the places of a query.

use super::{Done, Listed, Native, given::object};
use crate::{
    fault::null,
    value::{Object, Value},
};

/// What the query has to do with the weight of a word: its boost.
pub const QUERY: &str = "org.opensearch.index.similarity.ScriptedSimilarity.Query";
/// How many documents, different words of each and words the field has.
pub const FIELD: &str = "org.opensearch.index.similarity.ScriptedSimilarity.Field";
/// How many documents have the word, and how often they have it together.
pub const TERM: &str = "org.opensearch.index.similarity.ScriptedSimilarity.Term";
/// How long the text is, and how often it has the word.
pub const DOC: &str = "org.opensearch.index.similarity.ScriptedSimilarity.Doc";
/// The first and the last position of a place, and how many between them count for nothing.
pub const INTERVAL: &str = "org.opensearch.index.query.IntervalFilterScript.Interval";
/// A word of a text: its letters, position, the step to it, how many positions it takes, where it starts and ends, its type,
/// and whether it is a keyword.
pub const TOKEN: &str = "org.opensearch.analysis.common.AnalysisPredicateScript.Token";

/// The number `at` a place among those that the object was made with.
fn fact(of: &[Value], at: usize) -> Done {
    match object(of, 0)? {
        Object::Facts(_, facts) => facts.get(at).cloned().ok_or_else(null),
        _ => Err(null()),
    }
}

const fn made(name: &'static str, has: &'static [(&'static str, Native)]) -> Listed {
    Listed {
        name,
        has,
        ..Listed::PLAIN
    }
}

pub(super) const CLASSES: &[Listed] = &[
    made(QUERY, &[("float getBoost()", |_, of| fact(of, 0))]),
    made(
        FIELD,
        &[
            ("long getDocCount()", |_, of| fact(of, 0)),
            ("long getSumDocFreq()", |_, of| fact(of, 1)),
            ("long getSumTotalTermFreq()", |_, of| fact(of, 2)),
        ],
    ),
    made(
        TERM,
        &[
            ("long getDocFreq()", |_, of| fact(of, 0)),
            ("long getTotalTermFreq()", |_, of| fact(of, 1)),
        ],
    ),
    made(
        DOC,
        &[
            ("int getLength()", |_, of| fact(of, 0)),
            ("float getFreq()", |_, of| fact(of, 1)),
        ],
    ),
    made(
        INTERVAL,
        &[
            ("int getStart()", |_, of| fact(of, 0)),
            ("int getEnd()", |_, of| fact(of, 1)),
            ("int getGaps()", |_, of| fact(of, 2)),
        ],
    ),
    Listed {
        within: Some("analysis"),
        ..made(
            TOKEN,
            &[
                ("CharSequence getTerm()", |_, of| fact(of, 0)),
                ("int getPosition()", |_, of| fact(of, 1)),
                ("int getPositionIncrement()", |_, of| fact(of, 2)),
                ("int getPositionLength()", |_, of| fact(of, 3)),
                ("int getStartOffset()", |_, of| fact(of, 4)),
                ("int getEndOffset()", |_, of| fact(of, 5)),
                ("String getType()", |_, of| fact(of, 6)),
                ("boolean isKeyword()", |_, of| fact(of, 7)),
            ],
        )
    },
];
