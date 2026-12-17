use super::*;

#[test]
fn bearer_token_matching() {
    assert!(bearer_matches(Some("Bearer secret"), "secret"));
    assert!(bearer_matches(Some("bearer   secret  "), "secret"));
    assert!(!bearer_matches(None, "secret"));
    assert!(!bearer_matches(Some("Basic secret"), "secret"));
    assert!(!bearer_matches(Some("Bearer secre"), "secret"));
    assert!(!bearer_matches(Some("Bearer secret2"), "secret"));
}

#[test]
fn destructive_tools_require_confirm() {
    assert!(requires_confirm("ime_shutdown"));
    assert!(requires_confirm("ime_dict_clear_user_words"));
    assert!(requires_confirm("ime_dict_delete_word"));
    assert!(!requires_confirm("ime_get_status"));
    assert!(!requires_confirm("ime_dict_set_enabled"));
}

#[test]
fn write_tools_are_audited_without_logging_arguments() {
    assert!(is_audited_tool("ime_set_config"));
    assert!(is_audited_tool("ime_shutdown"));
    assert!(!is_audited_tool("ime_get_status"));
    assert!(!is_audited_tool("ime_test_input"));
}
