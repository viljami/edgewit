use super::*;

fn read(body: &Value) -> Controller {
    Controller::read(body).unwrap()
}

#[test]
fn a_controller_has_the_users_with_a_limit() {
    let hours = json!({"limit": "1", "unit": "HOURS"});
    let controller = read(&json!({"user_rate_limiter": {"ada": hours, "bob": {}}}));
    let shown = json!({"model_id": "m", "user_rate_limiter": {"ada": hours}});
    assert_eq!(controller.show("m"), shown);
    for body in [json!({}), json!({"user_rate_limiter": null})] {
        assert_eq!(read(&body), Controller::default());
    }
    assert!(Controller::read(&json!({"user_rate_limiter": {"ada": {"limit": "x"}}})).is_err());
}

#[test]
fn a_change_names_users() {
    let mut controller = read(&json!({"user_rate_limiter": {
        "ada": {"limit": "1", "unit": "HOURS"}, "bob": {"limit": "2", "unit": "HOURS"},
    }}));
    controller.update(read(&json!({"user_rate_limiter": {
        "ada": {"limit": "5"}, "cy": {"limit": "3", "unit": "DAYS"},
    }})));
    let wanted = read(&json!({"user_rate_limiter": {
        "ada": {"limit": "5", "unit": "HOURS"}, "bob": {"limit": "2", "unit": "HOURS"},
        "cy": {"limit": "3", "unit": "DAYS"},
    }}));
    assert_eq!(controller, wanted);
}
