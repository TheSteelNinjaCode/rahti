use super::*;

#[test]
fn bare_clean_keeps_three_days_and_removes() {
    assert_eq!(
        options(&[]),
        Ok(Options {
            dry_run: false,
            all: false,
            keep: Duration::from_secs(3 * DAY_SECS),
        })
    );
}

#[test]
fn the_keep_time_and_a_dry_run_are_options() {
    let parsed = options(&["--dry-run", "--older-than", "0"]).unwrap();
    assert!(parsed.dry_run);
    assert_eq!(parsed.keep, Duration::ZERO);
    assert!(options(&["--dry-run", "--all"]).unwrap().all);
}

#[test]
fn a_wrong_option_is_refused_with_its_name() {
    assert_eq!(
        options(&["--force"]),
        Err("unknown option `--force`".to_string())
    );
    assert!(options(&["--older-than", "soon"]).is_err());
    assert!(options(&["--older-than"]).is_err());
    assert!(options(&["--all", "--older-than", "1"]).is_err());
}
