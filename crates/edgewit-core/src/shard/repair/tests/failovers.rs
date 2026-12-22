//! Three copies through writes that reach some of them, failovers, restarts and repairs cut short, in many orders: a
//! copy that counts as in sync always holds what its primary holds.

use rstest::rstest;

use super::{Copy, lacks, parts};

/// A small generator of numbers, the same ones for the same seed.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % sides as u64).unwrap()
    }
}

struct Group {
    copies: Vec<Copy>,
    in_sync: [bool; 3],
    primary: usize,
    term: u64,
    /// Whether the replicas hold their primary's records without indexing them, as with segment replication.
    segments: bool,
    caught_up: usize,
    taken_back: usize,
    copied_whole: usize,
}

impl Group {
    fn new(segments: bool) -> Self {
        let copies: Vec<Copy> = (0..3).map(|_| Copy::new()).collect();
        copies[0].lead(1);
        for copy in &copies[1..] {
            copy.shard.follow(segments).unwrap();
        }
        Self {
            segments,
            copies,
            in_sync: [true; 3],
            primary: 0,
            term: 1,
            caught_up: 0,
            taken_back: 0,
            copied_whole: 0,
        }
    }

    /// A write of the primary; when it `dies`, its node is lost while sending: some of the replicas miss the write,
    /// and one in sync takes over.
    fn write(&mut self, dice: &mut Dice, dies: bool) {
        let id = format!("d{}", dice.roll(12));
        let source = format!("{{\"n\":{}}}", dice.roll(1000));
        let records = self.copies[self.primary].write(&id, (dice.roll(4) > 0).then_some(&source));
        for at in 0..3 {
            if at == self.primary || dies && dice.roll(2) == 0 {
                continue;
            }
            let sent = self.copies[at].shard.apply_replicated(&records, self.term);
            if self.in_sync[at] {
                sent.expect("a copy in sync takes every write");
            }
        }
        if dies {
            self.fail_over(dice);
        }
    }

    fn fail_over(&mut self, dice: &mut Dice) {
        let next: Vec<usize> = (0..3)
            .filter(|at| *at != self.primary && self.in_sync[*at])
            .collect();
        if next.is_empty() {
            return;
        }
        self.copies[self.primary].lead(0);
        self.copies[self.primary]
            .shard
            .follow(self.segments)
            .unwrap();
        self.primary = next[dice.roll(next.len())];
        self.term += 1;
        self.in_sync = [false; 3];
        self.in_sync[self.primary] = true;
        self.copies[self.primary].lead(self.term);
        self.copies[self.primary].shard.follow(false).unwrap();
    }

    fn restart(&mut self, at: usize) {
        let copy = std::mem::replace(&mut self.copies[at], Copy::new()).restarted();
        copy.lead(if at == self.primary { self.term } else { 0 });
        copy.shard
            .follow(self.segments && at != self.primary)
            .unwrap();
        self.copies[at] = copy;
    }

    /// Repairs copy `at`, or stops after one of the parts.
    fn repair(&mut self, dice: &mut Dice, at: usize) {
        if self.in_sync[at] {
            return;
        }
        let id = (self.caught_up + self.taken_back + self.copied_whole).to_string();
        let (source, held) =
            if let Some((source, held)) = lacks(&self.copies[self.primary], &self.copies[at]) {
                if source.back.is_some() {
                    self.taken_back += 1;
                } else {
                    self.caught_up += 1;
                }
                (source, Some(held))
            } else {
                self.copied_whole += 1;
                self.copies[at] = Copy::emptied(&id);
                self.copies[at].shard.follow(self.segments).unwrap();
                (self.copies[self.primary].shard.whole().unwrap(), None)
            };
        let all = parts(&source);
        let sent = if dice.roll(3) == 0 {
            dice.roll(all)
        } else {
            all
        };
        for part in 0..sent {
            self.copies[at]
                .take(&source, held.as_ref(), part, &id)
                .unwrap();
        }
        self.in_sync[at] = sent == all;
    }

    fn check(&self, step: usize) {
        let expected = self.copies[self.primary].docs();
        for at in (0..3).filter(|at| self.in_sync[*at]) {
            // Takes over for a moment, so what it only holds is indexed and compared too.
            self.copies[at].shard.follow(false).unwrap();
            assert_eq!(
                self.copies[at].docs(),
                expected,
                "step {step}: copy {at} and primary {}",
                self.primary
            );
            self.copies[at]
                .shard
                .follow(self.segments && at != self.primary)
                .unwrap();
        }
    }
}

#[rstest]
fn copies_in_sync_hold_what_their_primary_holds(
    #[values(1, 2, 3, 4, 5, 6, 7, 8)] seed: u64,
    #[values(false, true)] segments: bool,
) {
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let mut group = Group::new(segments);
    for step in 0..200 {
        match dice.roll(10) {
            0 => group.write(&mut dice, true),
            1 => group.restart(dice.roll(3)),
            2..=4 => {
                let at = dice.roll(3);
                group.repair(&mut dice, at);
                group.check(step);
            }
            _ => group.write(&mut dice, false),
        }
    }
    group.check(200);
    assert!(
        group.caught_up > 0 && group.taken_back > 0 && group.copied_whole > 0,
        "copies were repaired in every way"
    );
}
