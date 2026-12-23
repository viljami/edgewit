//! `flatten_graph`, after Lucene 10.6's `FlattenGraphFilter`: puts the paths of a graph, such as `synonym_graph`'s, over
//! each other, so that an index, which knows no paths, loses as little as it can.

use crate::analysis::token::{Step, Token, Tokens};

/// A place in the graph.
#[derive(Default)]
struct Input {
    known: bool,
    tokens: Vec<Token>,
    /// The first and the last place that its tokens go to.
    reach: Option<(usize, usize)>,
    /// The position it becomes.
    output: Option<usize>,
    /// How many of `tokens` have been given out.
    given: usize,
}

/// A position after the filter.
#[derive(Default)]
struct Output {
    known: bool,
    inputs: Vec<usize>,
    /// How many of `inputs` have been given out.
    given: usize,
    start: Option<usize>,
    end: Option<usize>,
}

struct Flattener {
    inputs: Vec<Input>,
    outputs: Vec<Output>,
    /// The place of the last token, and the position that is given out next.
    from: usize,
    next: usize,
    /// One more than the position of the last token given out.
    last: usize,
    last_start: usize,
    found: Vec<Step>,
}

/// The one at `at`, which is there from now on.
fn grown<T: Default>(list: &mut Vec<T>, at: usize) -> &mut T {
    if list.len() <= at {
        list.resize_with(at + 1, T::default);
    }
    &mut list[at]
}

pub fn apply(tokens: &mut Tokens<'_>) {
    let (steps, after) = tokens.take();
    let mut flattener = Flattener {
        inputs: vec![Input {
            known: true,
            output: Some(0),
            ..Input::default()
        }],
        outputs: vec![Output {
            known: true,
            inputs: vec![0],
            start: Some(0),
            ..Output::default()
        }],
        from: 0,
        next: 0,
        last: 0,
        last_start: 0,
        found: Vec::with_capacity(steps.len()),
    };
    let mut started = false;
    for (step, token) in steps {
        // Lucene starts one place before the first.
        let moved = size(step) - usize::from(!std::mem::replace(&mut started, true) && step > 0);
        flattener.add(moved, step, token);
        flattener.give(false);
    }
    flattener.give(true);
    tokens.put(flattener.found, after);
}

fn size(step: u32) -> usize {
    usize::try_from(step).unwrap_or(usize::MAX)
}

impl Flattener {
    fn output_of(&self, input: usize) -> usize {
        self.inputs
            .get(input)
            .and_then(|input| input.output)
            .unwrap_or(0)
    }

    fn add(&mut self, moved: usize, step: u32, token: Token) {
        let before = (self.from + moved).checked_sub(size(step));
        self.from += moved;
        let to = self.from + size(token.length);
        if grown(&mut self.inputs, self.from).known {
            self.cross_hole(before, step, token.start);
            let output = self.output_of(self.from);
            let output = grown(&mut self.outputs, output);
            output.start = output.start.max(Some(token.start));
        } else {
            self.recover(before, token.start);
        }
        let end = token.end;
        let source = &mut self.inputs[self.from];
        source.reach = Some(match source.reach {
            Some((first, last)) => (first.min(to), last.max(to)),
            None => (to, to),
        });
        source.tokens.push(token);
        let output = source.output.unwrap_or(0) + 1;
        let target = grown(&mut self.inputs, to);
        target.known = true;
        if target.output.is_none_or(|before| output > before) {
            if let Some(before) = target.output.replace(output) {
                self.outputs[before].inputs.retain(|input| *input != to);
            }
            grown(&mut self.outputs, output).inputs.push(to);
        }
        let output = self.output_of(to);
        let output = grown(&mut self.outputs, output);
        output.end = Some(output.end.map_or(end, |before| before.min(end)));
    }

    /// Finds a new position for the place of a token that comes after a missing word, if it has that of another path's
    /// end.
    fn cross_hole(&mut self, before: Option<usize>, step: u32, start: usize) {
        let Some(before) = before.filter(|_| step > 1) else {
            return;
        };
        let at = self.output_of(self.from);
        let source = grown(&mut self.inputs, before);
        let (output, reach) = (source.output, source.reach);
        // Lucene has -1 for a place without a position.
        let near = output.map_or(at == 0, |output| at.saturating_sub(output) <= 1);
        if !near || reach.is_some_and(|(first, _)| first == self.from) {
            return;
        }
        let from = self.from;
        self.outputs[at].inputs.retain(|input| *input != from);
        self.inputs[from].output = None;
        let end = self.outputs[at].end;
        self.recover(Some(before), start);
        let output = self.output_of(from);
        self.outputs[output].end = end;
    }

    /// Finds a position for a place that no token has led to.
    fn recover(&mut self, before: Option<usize>, start: usize) {
        self.inputs[self.from].known = true;
        let highest = self.outputs.len() - 1;
        let at = match before {
            Some(before) => match grown(&mut self.inputs, before).reach {
                Some((first, _)) if first < self.from => {
                    self.inputs[first].output.map_or(0, |output| output + 1)
                }
                _ => highest,
            },
            None => highest + 1,
        };
        self.inputs[self.from].output = Some(at);
        let output = grown(&mut self.outputs, at);
        output.start = if output.known {
            output.start.max(Some(start))
        } else {
            Some(start)
        };
        output.known = true;
        output.inputs.push(self.from);
    }

    /// Gives out the tokens of the positions that no later token can change; all of them when it is `done`.
    fn give(&mut self, done: bool) {
        while self.next + 1 < self.outputs.len() {
            let output = &self.outputs[self.next];
            let Some(&input) = output.inputs.get(output.given) else {
                self.next += 1;
                continue;
            };
            let reach = output
                .inputs
                .iter()
                .filter_map(|input| self.inputs[*input].reach);
            let furthest = reach.map(|(_, last)| last).max();
            if !done && furthest.is_some_and(|furthest| furthest > self.from) {
                return;
            }
            let source = &mut self.inputs[input];
            let Some(token) = source.tokens.get(source.given).cloned() else {
                self.pass();
                continue;
            };
            source.given += 1;
            let all = source.given == source.tokens.len();
            let target = self.output_of(input + size(token.length));
            let end = grown(&mut self.outputs, target).end.unwrap_or(0);
            let start = self.outputs[self.next]
                .start
                .unwrap_or(0)
                .max(self.last_start);
            self.last_start = start;
            let position = self.next + 1;
            let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
            self.found.push((
                count(position - self.last),
                Token {
                    start,
                    end: end.max(start),
                    length: count(target.saturating_sub(self.next)),
                    ..token
                },
            ));
            self.last = position;
            if all {
                self.pass();
            }
        }
    }

    /// Goes on to the next place of the position, or to the next position.
    fn pass(&mut self) {
        let output = &mut self.outputs[self.next];
        output.given += 1;
        if output.given >= output.inputs.len() {
            self.next += 1;
        }
    }
}
