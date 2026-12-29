# 0484: Algorithms that learn from rows

- Date: 2026-12-29
- Changes: [ADR 0340](0340-models-over-the-network.md)

## Context

ML Commons has algorithms of its own beside the models it calls: `_train/{algorithm}` lets one learn from rows of numbers and
keeps a model, `_predict/{algorithm}/{id}` asks that model about other rows, `_train_predict/{algorithm}` does both at once and
keeps nothing. The rows are in the request, or are the documents that a search finds. PPL's `kmeans`, `ad` and `ml` use the same
algorithms. We had planned to leave them out, since a notebook does the same. But they are 3 of the 22 requests that kept Edgewit
from OpenSearch's API, dashboards and PPL queries use them, and everything they need is there: models, tasks, searches as a user.

`_execute/{algorithm}` runs what keeps no model: it finds the groups behind a change of a metric.

## Decision

- **A crate of its own, `edgewit-learn`,** has the tables, the requests and the algorithms, without HTTP and without storage.
- **Edgewit's k-means begins with fixed random numbers.** The first centres are chosen as k-means++ does, far from each other, and the
  groups are numbered in the order in which the rows meet them. The same rows give the same answer each time. OpenSearch begins
  anywhere, so its numbers and sometimes its groups change from one request to the next.
- **The regressions take the same steps as OpenSearch's.** Its library, Tribuo, starts from a seed that the request can name, so its models can be
  had again. We draw the same random numbers (Java's `SplittableRandom`), take the rows in the same order and use the same formulas, also
  those of the seven rules for the length of a step. 160 models that Tribuo 4.2.1 learned are kept as a test, and ours say the same to
  nine digits. That includes a slip of the library: its Adam multiplies where the published one divides.
- **Answers and errors are OpenSearch's,** recorded on 3.10.1: also the 400 `Unsupported algorithm: KMEANS` for 0 groups, and the 500
  `the value isn't Double type` for a text among the numbers.
- **The forests are ours already.** `batch_rcf` and `fit_rcf` use the port of Amazon's random cut forest that the detectors have, with a fixed
  seed. `fit_rcf` in OpenSearch uses an older version of it, so scores differ a little. `rcf_summarize` is the same library's.
- **PPL's `kmeans` and `ad` run beside the query, in the pool of the searches;** `ml` with `train` or `predict` goes through the API with the
  caller's rights, since the cluster manager keeps the models. All need the permission that the API needs, as in OpenSearch.
- **PPL takes the documented names of arguments and refuses others.** OpenSearch's `ml` reads other names than it documents and ignores
  what it does not know, so `centroids=3` gives two groups there. We take both names.
- **`anomaly_localization` reads all groups in pages,** and keeps only the best while it does. OpenSearch estimates the first stretch with a
  sketch and asks again for each stretch.
- **`metrics_correlation` is refused** with the text of an OpenSearch where it is turned off, its default. It needs a PyTorch model.
- **The search for the rows is a request of the caller.** Who may not read an index cannot train on it, and hidden fields stay hidden.
- **Training waits for its turn among the searches,** so it cannot take more processors than they do. It stops when its client leaves.
- **A trained model is one more kind of model in `_ml/ml.json`.** It has no group, is never deployed, and any node of a cluster answers
  for it. The cluster manager trains it, since it keeps it. A node before 34.1 cannot read such a model, so training is refused until
  every node has that version.

## Not chosen

- The library that OpenSearch uses, Tribuo, is Java. Its model format is Java's serialization, so models cannot move between the two.
- NaN as an answer. Weights that grow beyond all numbers are refused with a 400 that names `learning_rate`; OpenSearch keeps the
  model and answers `NaN`.
- Labels that are numbers or flags. OpenSearch refuses them, and so do we.
- `model_content`, which OpenSearch shows with a trained model when asked for it: it is that same format.

## Consequences

- `DELETE …/models/{id}` removes a trained model. `PUT` answers 403, as in OpenSearch. `_deploy` answers 400, where OpenSearch
  begins a task that fails.
- `_train_predict` with a regression is a 400 that says to train first. OpenSearch answers a 500 with a Java class that cannot be cast.
- Of ML Commons, `_batch_predict` and algorithms that need PyTorch are left.
