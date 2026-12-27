use rstest::rstest;

use super::{Limits, Resource, check_total};

fn cpu(share: f64) -> Limits {
    [(Resource::Cpu, share)].into()
}

#[rstest]
#[case::whole(cpu(0.5), [cpu(0.25), cpu(0.25)], true)]
#[case::more(cpu(0.5), [cpu(0.5), cpu(0.25)], false)]
#[case::another_resource([(Resource::Memory, 1.0)].into(), [cpu(0.5), cpu(0.5)], true)]
fn groups_share_what_there_is(
    #[case] limits: Limits,
    #[case] others: [Limits; 2],
    #[case] fits: bool,
) {
    let checked = check_total(&limits, &others.iter()).map_err(|refused| refused.reason);
    let reason = "Total resource allocation for cpu will go above the max limit of 1.0.";
    assert_eq!(checked, if fits { Ok(()) } else { Err(reason.to_owned()) });
}
