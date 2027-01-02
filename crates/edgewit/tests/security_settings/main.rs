//! Settings of OpenSearch's security plugin that reach past the roles (ADRs 0514 and 0515), on the built binary: it reads most of
//! them once, when it starts. What is expected is what OpenSearch 3.10.1 answers with its security plugin, where a
//! test does not say otherwise.

mod acting;
mod closed;
mod hidden;
mod node;
mod switched_off;
