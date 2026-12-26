use super::*;

const MINUTE: i64 = 60_000;

fn schedules(all: &[(&str, &str)]) -> Schedules {
    let all = all.iter().map(|(id, cron)| {
        let schedule = Schedule {
            cron: (*cron).to_owned(),
            user: None,
        };
        ((*id).to_owned(), schedule)
    });
    all.collect()
}

fn ids(due: Vec<(String, Schedule)>) -> Vec<String> {
    due.into_iter().map(|(id, _)| id).collect()
}

#[test]
fn a_schedule_is_due_once_each_time() {
    let all = schedules(&[
        ("each", "* * * * *"),
        ("fifth", "*/5 * * * *"),
        ("bad", "x"),
    ]);
    let mut next = HashMap::new();
    let start = 100 * MINUTE;
    assert_eq!(ids(due(&mut next, &all, start)), [""; 0]);
    assert_eq!(ids(due(&mut next, &all, start + MINUTE - 1)), [""; 0]);
    assert_eq!(ids(due(&mut next, &all, start + MINUTE)), ["each"]);
    assert_eq!(ids(due(&mut next, &all, start + MINUTE + 1000)), [""; 0]);
    assert_eq!(
        ids(due(&mut next, &all, start + 5 * MINUTE)),
        ["each", "fifth"]
    );
}

#[test]
fn a_schedule_that_changed_begins_anew() {
    let mut next = HashMap::new();
    let start = 100 * MINUTE;
    due(&mut next, &schedules(&[("a", "* * * * *")]), start);
    let changed = schedules(&[("a", "*/5 * * * *")]);
    assert_eq!(ids(due(&mut next, &changed, start + MINUTE)), [""; 0]);
    assert_eq!(ids(due(&mut next, &changed, start + 5 * MINUTE)), ["a"]);
    due(&mut next, &Schedules::new(), start + 6 * MINUTE);
    assert_eq!(next.len(), 0);
}
