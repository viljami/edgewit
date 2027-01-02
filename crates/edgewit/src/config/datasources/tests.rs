use crate::config::load;

#[test]
fn the_authorities_come_from_a_variable() {
    let vars = [
        ("EDGEWIT_DATA_DIR", "/data"),
        ("EDGEWIT_DATASOURCES__CA_FILE", "/etc/ca.pem"),
    ];
    let env = vars.map(|(name, value)| (name.to_owned(), value.to_owned()));
    let config = load(Vec::new(), env).expect("a valid config");

    assert_eq!(config.datasources.ca_file, Some("/etc/ca.pem".into()));
}
