use super::*;

#[test]
fn the_types_are_those_of_opensearch() {
    let names: Vec<&str> = names().collect();
    assert_eq!(
        names,
        [
            "ad_ldap",
            "apache_access",
            "azure",
            "cloudtrail",
            "dns",
            "github",
            "gworkspace",
            "linux",
            "m365",
            "network",
            "okta",
            "others_application",
            "others_apt",
            "others_cloud",
            "others_compliance",
            "others_macos",
            "others_proxy",
            "others_web",
            "s3",
            "test_windows",
            "vpcflow",
            "waf",
            "windows",
        ]
    );
}

#[test]
fn fields_have_names_in_the_common_schema() {
    let linux = fields("LINUX").expect("a type in any case");
    assert_eq!(linux["CommandLine"], "process.command_line");
    assert_eq!(fields("nope"), None);
}
