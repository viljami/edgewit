//! The code that `PyTorch` writes for the ends of sparse models.

use rstest::rstest;

use super::*;

#[rstest]
#[case::once("v = torch.log(torch.add(torch.relu(x), CONSTANTS.c0))", Some((1, Least::None)))]
#[case::twice(
    "a = torch.add(torch.log(torch.add(torch.relu(x), 1)), 1)\nv = torch.log(a)",
    Some((2, Least::None))
)]
#[case::in_one_step("v = torch.log1p(torch.relu(x))", Some((1, Least::None)))]
#[case::a_share(
    "v = torch.log(torch.relu(x))\nm = torch.mul(torch.unsqueeze(_9, 1), 0.25)\ny = torch.mul(v, torch.gt(v, m))",
    Some((1, Least::Share(0.25)))
)]
#[case::a_constant(
    "v = torch.log(torch.relu(x))\ny = torch.mul(v, torch.gt(v, torch.mul(_9, CONSTANTS.c3)))",
    Some((1, Least::Constant(3)))
)]
#[case::another_way(
    "v = torch.log(torch.relu(x))\ny = torch.mul(v, torch.gt(v, torch.mean(v, [1, 2])))",
    Some((1, Least::Other))
)]
#[case::the_distances_of_mpnet("v = torch.log(torch.div(x, 16))", None)]
#[case::the_layers("v = torch.relu(x)", None)]
fn the_end_of_a_script_is_understood(#[case] code: &str, #[case] end: Option<(usize, Least)>) {
    assert_eq!(read(code), end);
}
