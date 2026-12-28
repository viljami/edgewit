use rstest::rstest;

use crate::sql::{expression::Expr, parser::select_of};

fn expr(text: &str) -> Expr {
    let select = select_of(&format!("SELECT * FROM a WHERE {text}"));
    select.filter.unwrap_or_else(|| panic!("{text}"))
}

/// Every form an expression has, on the field `zz`, and the same on `yy`.
#[rstest]
#[case::a_field("zz")]
#[case::a_value_among_rows("zz in (select i from b)")]
#[case::a_sign("-zz")]
#[case::not("not zz")]
#[case::null("zz IS NULL")]
#[case::a_cast("cast(zz AS int)")]
#[case::an_interval("interval zz day")]
#[case::a_sum("1 + zz")]
#[case::a_comparison("zz > 1")]
#[case::joined("b or zz")]
#[case::like("zz LIKE 'a%'")]
#[case::regexp("zz REGEXP 'a'")]
#[case::between("1 between 0 and zz")]
#[case::a_list("1 in (2, zz)")]
#[case::a_case("case zz when 1 then 2 end")]
#[case::a_when("case when zz then 2 end")]
#[case::a_then("case when b then zz end")]
#[case::an_else("case when b then 1 else zz end")]
#[case::a_call("abs(zz)")]
#[case::an_aggregate("max(zz)")]
#[case::the_rows_of_an_aggregate("count(*) FILTER(WHERE zz)")]
fn a_part_is_replaced_wherever_it_is(#[case] text: &str) {
    let found = expr(text).replaced(&|part| {
        (*part == Expr::Field("zz".to_owned())).then(|| Expr::Field("yy".to_owned()))
    });

    assert_eq!(found, expr(&text.replace("zz", "yy")));
    let mut names = Vec::new();
    found.fields(&mut names);
    assert!(names.contains(&"yy".to_owned()), "{names:?}");
}

#[test]
fn aggregates_are_found_once_and_not_inside_each_other() {
    let mut found = Vec::new();

    expr("abs(max(n)) > max(n) and count(*) > 1 and max(1 + min(n)) > 1").aggregates(&mut found);

    let shown: Vec<Expr> = found.into_iter().map(Expr::from).collect();
    assert_eq!(
        shown,
        [expr("max(n)"), expr("count(*)"), expr("max(1 + min(n))")]
    );
}

#[rstest]
#[case::one("n", 1)]
#[case::three("n + 1", 3)]
#[case::six("abs(n + 1) > 2", 6)]
fn the_size_counts_every_part(#[case] text: &str, #[case] size: usize) {
    assert_eq!(expr(text).size(), size);
}

/// Those that stand in another are its own matter.
#[test]
fn subqueries_are_found_where_they_stand() {
    let text = "n > (select 1) and not ((select 2) in (select 3)) or exists (select 4)";
    let expr = expr(text);
    let mut found = Vec::new();
    expr.subqueries(&mut found);

    let shown = |text: &str| self::expr(text);
    assert_eq!(
        found,
        [
            &shown("(select 1)"),
            &shown("(select 2) in (select 3)"),
            &shown("exists (select 4)")
        ]
    );
}

#[test]
fn the_names_that_an_expression_for_values_gives_are_no_fields() {
    let read = |text: &str| {
        let tokens = crate::sql::lexer::tokens(text).unwrap_or_default();
        super::super::parse(&tokens, &mut 0, super::super::Dialect::Ppl, |_| false)
            .unwrap_or_else(|at| panic!("{text}: {at}"))
    };
    let found = read("transform(list, x -> x + y)");
    let mut names = Vec::new();
    found.fields(&mut names);

    assert_eq!(names, ["list", "y"]);

    let replaced = found.replaced(&|part| match part {
        Expr::Field(name) if name != "list" => Some(Expr::Field("z".to_owned())),
        _ => None,
    });
    assert_eq!(replaced, read("transform(list, x -> x + z)"));
}
