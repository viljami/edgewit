//! `html_strip`, against what OpenSearch 3.10.1 answers.

use rstest::rstest;
use serde_json::json;

use super::super::tests::run;
use super::strip;

#[rstest]
#[case(
    "<p>Hello <b>World</b>&amp;&lt;x&gt; &nbsp;&#65;&#x42;</p><script>bad()</script>done<br/>x<!-- c -->y",
    "\nHello World&<x>  AB\n\ndone\nxy"
)]
#[case("<div>a</div><div>b</div>\n<p>c</p>", "\na\n\nb\n\n\nc\n")]
#[case(
    "a < b > c &unknown; &copy; <style>x</style>z",
    "a  c &unknown; \u{a9} \nz"
)]
#[case(
    "<li>one</li><li>two</li><h1>t</h1><span>s</span><td>q</td>",
    "\none\n\ntwo\n\nt\ns\nq\n"
)]
#[case(
    "<a href=\"x\">link</a> <img src=x> <unknowntag>u</unknowntag>",
    "link  \nu\n"
)]
#[case(
    "x<1 a<b &amp b &AMP; &Amp; &#0; &#xZZ; &#1234567; <!DOCTYPE html>d<?php x ?>p<![CDATA[<c>]]>e",
    "x<1 a<b &amp b & &Amp; \u{0} &#xZZ; &#1234567; dp<c>e"
)]
#[case(
    "<p class=\"a>b\">t</p><P>U</P><b\nclass=x>v</b><br>w",
    "\nt\n\nU\nv\nw"
)]
#[case("<unclosed a <b>z</b> <a>", "<unclosed a z ")]
#[case(
    "<script>a</script b>c<SCRIPT>if (a<b) x</SCRIPT>d<style type=x>s</style>e",
    "\nc\nd\ne"
)]
#[case(
    "<b>&nbsp;&apos;&AMP;&LT;&Lt;&COPY;&EURO;&#X41;&#65&#x;</b>",
    " '&<&Lt;\u{a9}&EURO;A&#65&#x;"
)]
#[case("<b>&#55296;x</b>", "\u{fffd}x")]
#[case("<b>a</b><!-- unterminated", "a")]
#[case("<b>a</b><script>no end", "a")]
#[case("< /p >x<p/>y<p / >z", "< /p >x\ny\nz")]
#[case("<b>a</b><3 <a1-b.c:d_e>f</a1-b.c:d_e> <_x>g", "a<3 \nf\n \ng")]
#[case("<br>x\r\ny<b>z</b>", "\nx\r\nyz")]
#[case("a<!---->b<!-- -- -->c<!--->d-->e<>", "abce<>")]
#[case("&lt;no tags&gt;", "&lt;no tags&gt;")]
fn html_is_stripped_as_opensearch_strips_it(#[case] html: &str, #[case] text: &str) {
    assert_eq!(strip(html), text);
}

#[test]
fn html_strip_changes_each_string_of_a_list() {
    let out = run(
        &json!({"html_strip": {"field": "m", "target_field": "t"}}),
        &json!({"m": ["<i>a</i>", "b"]}),
    );
    assert_eq!(out, Ok(json!({"m": ["<i>a</i>", "b"], "t": ["a", "b"]})));
}
