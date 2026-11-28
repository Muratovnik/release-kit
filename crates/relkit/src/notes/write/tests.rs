//! Where `--write` puts an entry, on changelogs the cases do not spell.

use super::*;

const ENTRY: &str = "## [1.1.0]\n\n- added\n";

#[test]
fn the_entry_goes_after_the_title_and_unreleased_and_before_the_newest_release() {
    let changelog =
        "# Changelog\n\nProse.\n\n## Unreleased\n\n- pending\n\n## [1.0.0]\n\n- first\n";
    assert_eq!(
        compose(changelog, ENTRY),
        "# Changelog\n\nProse.\n\n## Unreleased\n\n- pending\n\n## [1.1.0]\n\n- added\n\n\
         ## [1.0.0]\n\n- first\n"
    );
    // A release heading without brackets is an entry too; one without a blank line
    // before it still gets one.
    assert_eq!(
        compose("# Changelog\n## v1.0.0\n- first\n", ENTRY),
        "# Changelog\n\n## [1.1.0]\n\n- added\n\n## v1.0.0\n- first\n"
    );
}

#[test]
fn without_a_release_the_entry_goes_at_the_end() {
    assert_eq!(compose("", ENTRY), "## [1.1.0]\n\n- added\n");
    assert_eq!(
        compose("# Changelog\n\n\n", ENTRY),
        "# Changelog\n\n\n## [1.1.0]\n\n- added\n"
    );
    assert_eq!(
        compose("# Changelog\n\n## [Unreleased]\n- x", ENTRY),
        "# Changelog\n\n## [Unreleased]\n- x\n\n## [1.1.0]\n\n- added\n"
    );
    // A version heading inside code or a comment is not a release.
    assert_eq!(
        compose("# Changelog\n\n<!--\n## [0.9.0]\n-->\n", ENTRY),
        "# Changelog\n\n<!--\n## [0.9.0]\n-->\n\n## [1.1.0]\n\n- added\n"
    );
}

#[test]
fn the_entry_takes_the_changelog_s_newlines() {
    assert_eq!(
        compose("# Changelog\r\n\r\n## [1.0.0]\r\n- first\r\n", ENTRY),
        "# Changelog\r\n\r\n## [1.1.0]\r\n\r\n- added\r\n\r\n## [1.0.0]\r\n- first\r\n"
    );
    assert_eq!(
        compose("# Changelog\n", "## [1.1.0]\r\n\r\n- added\r\n\r\n\r\n"),
        "# Changelog\n\n## [1.1.0]\n\n- added\n"
    );
}
