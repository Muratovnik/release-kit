//! Unit tests of relkit.toml loading. Where a table says "the reference answered", the
//! expectation is what the Python reference 0.37.0 returned for the same input.

use super::release::format_markup;
use super::*;

const VALID_RELEASE: &str = r#"
[release]
version_file = "VERSION"
version_pattern = '^([0-9.]+)$'
assets = []
checks = [["make", "check"]]
smoke = [["make", "smoke"]]
smoke_platforms = ["linux"]
"#;

fn parsed(text: &str) -> Result<Config> {
    parse(Path::new("repository"), text)
}

fn refusal(text: &str) -> String {
    match parsed(text) {
        Ok(_) => panic!("accepted:\n{text}"),
        Err(error) => error.to_string(),
    }
}

/// A [release] table: the valid one with `change` lines replacing or adding keys.
fn release_with(change: &str) -> String {
    let keys: Vec<&str> = change
        .lines()
        .filter_map(|line| line.split_once(" = ").map(|(key, _)| key.trim()))
        .collect();
    let kept: Vec<&str> = VALID_RELEASE
        .lines()
        .filter(|line| {
            !line
                .split_once(" = ")
                .is_some_and(|(key, _)| keys.contains(&key.trim()))
        })
        .collect();
    format!("{}\n{change}\n", kept.join("\n"))
}

#[test]
fn an_empty_exposure_table_loads_the_defaults() {
    let config = parsed("[exposure]\n").expect("valid");
    assert_eq!(config.exposure, Exposure::default());
    assert_eq!(config.exposure.betterleaks_config, ".betterleaks.toml");
    assert_eq!(config.changelog, Changelog::default());
    assert!(config.release.is_none());
    assert_eq!(config.root, Path::new("repository"));
}

#[test]
fn every_exposure_key_loads_in_its_normalised_form() {
    let config = parsed(
        r#"
[exposure]
exclude = ["tests/fixtures/*"]
private_paths = ["./notes/"]
private_files = ["docs//plan.md"]
private_suffixes = [".local"]
required_ignores = [".cache"]
allowed_users = ["someone"]
betterleaks_config = "config/leaks.toml"
owner_identities = ["Some One <someone@example.invalid>"]
hosted_ci = "public-only"
forbid_png_metadata = true
forbid_ai_attribution = true
forbid_internal_planning = true
forbid_machine_observations = true
provenance_required = ["tests/data/**"]

[exposure.baseline]
"docs/./b.md" = ["home-directory"]
"a.md" = ["private-value", "personal-data"]

[exposure.providers.Someservice]
role = "product-data-provider"
allowed_surfaces = ["src/adapters/*"]

[exposure.provenance]
"tests/data/b/*" = "synthetic"
"tests/data/a/*" = "machine-derived"
"#,
    )
    .expect("valid");
    let exposure = config.exposure;
    assert_eq!(exposure.private_paths, ["notes"]);
    assert_eq!(exposure.private_files, ["docs/plan.md"]);
    assert_eq!(exposure.hosted_ci, Some(HostedCi::PublicOnly));
    assert!(exposure.forbid_png_metadata && exposure.forbid_machine_observations);
    // File order is kept, as the reference keeps a TOML table's order.
    assert_eq!(
        exposure.baseline,
        [
            ("docs/b.md".to_owned(), vec!["home-directory".to_owned()]),
            (
                "a.md".to_owned(),
                vec!["private-value".to_owned(), "personal-data".to_owned()]
            ),
        ]
    );
    assert_eq!(
        exposure.providers,
        [Provider {
            name: "Someservice".into(),
            role: ProviderRole::ProductDataProvider,
            allowed_surfaces: vec!["src/adapters/*".into()],
        }]
    );
    assert_eq!(
        exposure.provenance,
        [
            ("tests/data/b/*".to_owned(), ProvenanceKind::Synthetic),
            ("tests/data/a/*".to_owned(), ProvenanceKind::MachineDerived),
        ]
    );
}

#[test]
fn withdrawn_keys_are_refused_by_name() {
    for key in [
        "forbidden_suffixes = [\".bak\"]",
        "allowed_identities = []",
        "include_candidates = true",
        "inspect_archives = false",
        "check_secrets = true",
        "check_links = false",
    ] {
        let name = key.split(' ').next().expect("key");
        assert_eq!(
            refusal(&format!("[exposure]\n{key}\n")),
            format!(
                "withdrawn [exposure] key(s): {name}; this release no longer reads them, \
                 remove them from relkit.toml"
            )
        );
    }
    assert!(
        refusal("[exposure]\ncheck_links = true\ncheck_secrets = true\n")
            .starts_with("withdrawn [exposure] key(s): check_links, check_secrets;")
    );
    assert!(
        refusal("[changelog]\nsection_aliases = {}\n")
            .starts_with("withdrawn [changelog] key(s): section_aliases;")
    );
    assert!(
        refusal("[changelog.generator]\ncommand = [\"git\", \"cliff\"]\n")
            .starts_with("withdrawn [changelog.generator] key(s): command;")
    );
    assert!(
        refusal(&release_with("candidate_artifact = \"release-candidate\""))
            .starts_with("withdrawn [release] key(s): candidate_artifact;")
    );
    assert!(refusal("[changelog]\nprofile = \"legacy\"\n").contains("\"legacy\" is withdrawn"));
    let renamed = refusal("[changelog]\nprofile = \"vue-like\"\n");
    assert!(renamed.contains("\"vue-like\" is withdrawn"), "{renamed}");
    assert!(renamed.contains("conventional-changelog"), "{renamed}");
}

#[test]
fn unknown_keys_are_refused_by_name() {
    let cases = [
        (
            "[exposure]\nzeta = 1\nalpha = 2\n",
            "unknown [exposure] key(s): alpha, zeta",
        ),
        ("colour = 1\n", "unknown top-level key(s): colour"),
        (
            "[changelog]\ncolour = 1\n",
            "unknown [changelog] key(s): colour",
        ),
        (
            "[changelog.generator]\nengine = \"git-cliff\"\ncolour = 1\n",
            "unknown [changelog.generator] key(s): colour",
        ),
        (
            "[exposure.providers.Someservice]\nrole = \"product-data-provider\"\n\
             allowed_surfaces = [\"a\"]\ncolour = 1\n",
            "unknown [exposure.providers.Someservice] key(s): colour",
        ),
    ];
    for (text, expected) in cases {
        assert_eq!(refusal(text), expected, "{text}");
    }
    assert_eq!(
        refusal(&release_with("colour = \"red\"")),
        "unknown [release] keys: colour"
    );
}

#[test]
fn exposure_values_are_refused_as_the_reference_refuses_them() {
    let cases = [
        ("exposure = 1\n", "[exposure] must be a table"),
        (
            "[exposure]\nexclude = \"a\"\n",
            "exclude must be a list of strings",
        ),
        (
            "[exposure]\nforbid_png_metadata = 1\n",
            "forbid_png_metadata must be true or false",
        ),
        (
            "[exposure]\nbetterleaks_config = 1\n",
            "betterleaks_config must be a string",
        ),
        (
            "[exposure]\nprivate_suffixes = [\"local\"]\n",
            "private_suffixes entries must be non-empty file suffixes beginning with '.'",
        ),
        (
            "[exposure]\nprivate_suffixes = [\".a*\"]\n",
            "private_suffixes entries must be non-empty file suffixes beginning with '.'",
        ),
        (
            "[exposure]\nowner_identities = [\"A <a@example.invalid>\"]\n",
            "owner_identities scopes forbid_ai_attribution and has no effect without it",
        ),
        (
            "[exposure]\nhosted_ci = \"always\"\n",
            "hosted_ci must be one of: public-only",
        ),
        (
            "[exposure]\nhosted_ci = \"\"\n",
            "hosted_ci must be one of: public-only",
        ),
        (
            "[exposure.baseline]\n\"a.md\" = \"home-directory\"\n",
            "[exposure.baseline] must map a string path to a list of string finding kinds",
        ),
        (
            "[exposure.baseline]\n\"a.md\" = []\n\"./a.md\" = []\n",
            "[exposure.baseline] paths must be unique after normalization",
        ),
        (
            "[exposure.baseline]\n\"a/*.md\" = []\n",
            "[exposure.baseline] path must name an exact repository path, not a glob",
        ),
        (
            "[exposure]\nproviders = 1\n",
            "[exposure.providers] must be a table",
        ),
        (
            "[exposure.providers]\n\" x\" = {}\n",
            "[exposure.providers] must map provider names to tables",
        ),
        (
            "[exposure.providers]\nx = 1\n",
            "[exposure.providers] must map provider names to tables",
        ),
        (
            "[exposure.providers.x]\nrole = \"vendor\"\nallowed_surfaces = [\"a\"]\n",
            "provider x role must be one of: product-data-provider",
        ),
        (
            "[exposure.providers.x]\nrole = \"product-data-provider\"\nallowed_surfaces = []\n",
            "provider x allowed_surfaces must not be empty",
        ),
        (
            "[exposure.providers.x]\nrole = \"product-data-provider\"\n\
             allowed_surfaces = [\"../a\"]\n",
            "provider x allowed_surfaces must stay inside the guarded repository",
        ),
        (
            "[exposure.provenance]\n\"a/*\" = 1\n",
            "[exposure.provenance] must map path patterns to strings",
        ),
        (
            "[exposure.provenance]\n\"./a/*\" = \"real\"\n",
            "provenance for ./a/* must be one of: anonymized, machine-derived, synthetic",
        ),
        (
            "[exposure.provenance]\n\"a/*\" = \"synthetic\"\n\"./a/*\" = \"synthetic\"\n",
            "[exposure.provenance] paths must be unique after normalization",
        ),
    ];
    for (text, expected) in cases {
        assert_eq!(refusal(text), expected, "{text}");
    }
}

#[test]
fn portable_paths_answer_as_the_reference_does() {
    const STAY: &str = "key must stay inside the guarded repository";
    const SHAPE: &str = "key must be a non-empty portable repository-relative path";
    const PORTABLE: &str = "key must be portable across supported filesystems";
    const EXACT: &str = "key must name an exact repository path, not a glob";
    // What the reference answered for each value, without and with globs allowed.
    type Answer = std::result::Result<&'static str, &'static str>;
    let cases: &[(&str, Answer, Answer)] = &[
        ("docs", Ok("docs"), Ok("docs")),
        ("docs/", Ok("docs"), Ok("docs")),
        ("./docs", Ok("docs"), Ok("docs")),
        ("docs//a", Ok("docs/a"), Ok("docs/a")),
        ("docs/./a", Ok("docs/a"), Ok("docs/a")),
        ("a/.", Ok("a"), Ok("a")),
        (".", Err(STAY), Err(STAY)),
        ("..", Err(STAY), Err(STAY)),
        ("a/../b", Err(STAY), Err(STAY)),
        ("/abs", Err(STAY), Err(STAY)),
        ("//net", Err(STAY), Err(STAY)),
        ("", Err(SHAPE), Err(SHAPE)),
        (" docs", Err(SHAPE), Err(SHAPE)),
        ("docs ", Err(SHAPE), Err(SHAPE)),
        ("a\\b", Err(SHAPE), Err(SHAPE)),
        ("a\tb", Err(SHAPE), Err(SHAPE)),
        ("a\u{7f}b", Err(SHAPE), Err(SHAPE)),
        ("a\u{3000}", Err(SHAPE), Err(SHAPE)),
        ("\u{a0}a", Err(SHAPE), Err(SHAPE)),
        ("C:/x", Err(PORTABLE), Err(PORTABLE)),
        ("a:b", Err(PORTABLE), Err(PORTABLE)),
        ("a<b", Err(PORTABLE), Err(PORTABLE)),
        ("a\"b", Err(PORTABLE), Err(PORTABLE)),
        ("a|b", Err(PORTABLE), Err(PORTABLE)),
        ("dir./x", Err(PORTABLE), Err(PORTABLE)),
        ("dir /x", Err(PORTABLE), Err(PORTABLE)),
        ("con", Err(PORTABLE), Err(PORTABLE)),
        ("CON.txt", Err(PORTABLE), Err(PORTABLE)),
        ("lpt9.md", Err(PORTABLE), Err(PORTABLE)),
        ("com0", Ok("com0"), Ok("com0")),
        ("aux/x", Err(PORTABLE), Err(PORTABLE)),
        ("nul.", Err(PORTABLE), Err(PORTABLE)),
        ("docs/*.md", Err(EXACT), Ok("docs/*.md")),
        ("docs/[ab]", Err(EXACT), Ok("docs/[ab]")),
        ("a?b", Err(EXACT), Ok("a?b")),
    ];
    for (value, exact, glob) in cases {
        for (allow_glob, expected) in [(false, exact), (true, glob)] {
            let answer = portable_repository_path(value, "key", allow_glob);
            let answer = answer.as_deref().map_err(|error| error.0.as_str());
            assert_eq!(answer, *expected, "{value:?} with globs {allow_glob}");
        }
    }
}

#[test]
fn a_check_branch_names_its_jobs_and_another_branch_than_the_publication() {
    const HOSTED: &str = "publisher = \"github\"\nrepository = \"o/r\"\n";
    let release = parsed(&release_with(&format!(
        "{HOSTED}branch = \"main\"\ncheck_branch = \"ci/candidate\"\n\
         check_jobs = [\"check (linux)\"]"
    )))
    .expect("valid")
    .release
    .expect("declared");
    assert_eq!(release.check_branch, "ci/candidate");
    assert_eq!(release.check_jobs, ["check (linux)"]);

    const TOGETHER: &str = "release.check_branch and release.check_jobs are set together: the \
                            branch the release commit is checked on and the jobs that must pass \
                            there";
    const APART: &str = "release.check_branch must differ from release.branch, which it checks \
                         the release commit for";
    for (change, refusal_text) in [
        ("branch = \"main\"\ncheck_branch = \"candidate\"", TOGETHER),
        ("branch = \"main\"\ncheck_jobs = [\"check\"]", TOGETHER),
        (
            "branch = \"main\"\ncheck_branch = \"main\"\ncheck_jobs = [\"check\"]",
            APART,
        ),
        // Without the branch it publishes to, the check branch checks for nothing.
        (
            "check_branch = \"candidate\"\ncheck_jobs = [\"check\"]",
            APART,
        ),
        (
            "branch = \"main\"\ncheck_branch = \"+candidate\"\ncheck_jobs = [\"check\"]",
            "release.check_branch must be a branch name of ASCII letters, digits, '.', '_', '/' \
             and '-'",
        ),
        (
            "branch = \"main\"\ncheck_branch = \"candidate\"\ncheck_jobs = [\"a\", \"a\"]",
            "release.check_jobs must be a list of unique job names",
        ),
    ] {
        assert_eq!(
            refusal(&release_with(&format!("{HOSTED}{change}"))),
            refusal_text,
            "{change}"
        );
    }
}

#[test]
fn release_settings_answer_as_the_reference_does() {
    let release = parsed(VALID_RELEASE)
        .expect("valid")
        .release
        .expect("declared");
    assert_eq!(release.publisher, Publisher::Directory);
    assert!(!release.require_provenance);
    assert_eq!((release.timeout, release.command_timeout), (1800, 600));
    assert_eq!(release.directory, ".cache/releases");
    assert_eq!(release.remote, "origin");

    const LOCAL: &str = "local preparation requires no workflow, CI jobs or hosted build \
                         provenance; use publisher=github-actions explicitly for those \
                         capabilities";
    const HOSTED: &str = "publisher = \"github-actions\"\nrepository = \"o/r\"\n\
                          workflow = \".github/workflows/release.yml\"\nrequired_jobs = [\"build\"]";
    // What the reference answered for the valid table with each change.
    let refused = [
        ("repository = 1", "release.repository must be a string"),
        (
            "publisher = \"ftp\"",
            "release.publisher must be directory, github or github-actions",
        ),
        (
            "publisher = \"ftp\"\ndirectory = 1",
            "release.directory must be a string",
        ),
        (
            "publisher = \"github\"",
            "release.repository must be a GitHub OWNER/REPO",
        ),
        (
            "publisher = \"github-actions\"\nrepository = \"o/r\"",
            "release.workflow must name an exact .github/workflows YAML file",
        ),
        ("require_provenance = true", LOCAL),
        ("require_provenance = \"yes\"", LOCAL),
        ("candidate_jobs = [\"x\"]", LOCAL),
        ("candidate_jobs = [\"a\", \"a\"]", LOCAL),
        (
            "branch = \"main\"",
            "directory publication has no hosting repository or branch push",
        ),
        (
            "directory = \"./out\"",
            "release path must be portable and repository-relative: './out'",
        ),
        (
            "directory = \"a//b\"",
            "release path must be portable and repository-relative: 'a//b'",
        ),
        (
            "directory = \".GIT/x\"",
            "release path must be portable and repository-relative: '.GIT/x'",
        ),
        (
            "directory = \"out/*\"",
            "release path must name an exact repository path, not a glob",
        ),
        (
            "remote = \"-x\"",
            "release.remote must name a configured Git remote",
        ),
        (
            "version_file = \"../VERSION\"",
            "release path must stay inside the guarded repository",
        ),
        (
            "version_pattern = '[0-9]+'",
            "release.version_pattern needs exactly one capturing group",
        ),
        (
            "version_pattern = '(a)(b)'",
            "release.version_pattern needs exactly one capturing group",
        ),
        (
            "assets = \"x\"",
            "release.assets must be a list of unique strings; empty publishes no files",
        ),
        (
            "assets = [\"a\", \"a\"]",
            "release.assets must be a list of unique strings; empty publishes no files",
        ),
        (
            "smoke_platforms = []",
            "release.smoke_platforms must be a nonempty list of unique strings",
        ),
        (
            "smoke_platforms = [\"beos\"]",
            "release.smoke_platforms supports linux, darwin, win32",
        ),
        (
            "build = [[\"make\"]]",
            "release.build must be empty when release.assets is empty",
        ),
        (
            "checksum_file = \"SUMS\"",
            "release.checksum_file needs a nonempty release.assets",
        ),
        (
            "assets = [\"x-{name}.zip\"]\nbuild = [[\"make\"]]",
            "asset templates only support {version} and {tag}",
        ),
        (
            "assets = [\"x y.zip\"]\nbuild = [[\"make\"]]",
            "invalid exact release asset filename: 'x y.zip'",
        ),
        (
            "assets = [\"con.zip\"]\nbuild = [[\"make\"]]",
            "release asset filename is reserved on Windows",
        ),
        (
            "assets = [\"x.\"]\nbuild = [[\"make\"]]",
            "invalid exact release asset filename: 'x.'",
        ),
        (
            "assets = [\"x-}.zip\"]\nbuild = [[\"make\"]]",
            "Single '}' encountered in format string",
        ),
        (
            "assets = [\"x.zip\"]",
            "release.build must be a nonempty list of argv arrays",
        ),
        (
            "checks = []",
            "release.checks must be a nonempty list of argv arrays",
        ),
        (
            "checks = [[\"a\"], [\"a\"]]",
            "release.checks contains a duplicate command in the same phase",
        ),
        (
            "checks = [[\"a\\u0000\"]]",
            "release.checks must be a nonempty list of argv arrays",
        ),
        (
            "checks = [[\"{bogus}\"]]",
            "unknown release command placeholder; escape literal braces as {{ }}",
        ),
        (
            "checks = [[\"a}\"]]",
            "Single '}' encountered in format string",
        ),
        (
            "require_guard = 1",
            "release.require_guard must be true or false",
        ),
        (
            "owner_audit = true",
            "release.owner_audit requires require_guard = true",
        ),
        ("timeout = 0", "release.timeout must be 1..86400 seconds"),
        ("timeout = true", "release.timeout must be 1..86400 seconds"),
        (
            "command_timeout = 86401",
            "release.command_timeout must be 1..86400 seconds",
        ),
    ];
    for (change, expected) in refused {
        assert_eq!(refusal(&release_with(change)), expected, "{change}");
    }
    assert_eq!(refusal("release = \"x\"\n"), "[release] must be a table");
    let incomplete = refusal(&release_with("smoke = 1").replace("smoke = 1", ""));
    assert_eq!(
        incomplete,
        "incomplete [release] settings: missing required key(s): smoke"
    );

    // The reference accepted each of these.
    for change in [
        "publisher = \"github\"\nrepository = \"owner/repo\"",
        HOSTED,
        "workflow = \".github/workflows/release.yml\"\nrepository = \"o/r\"\nrequired_jobs = [\"b\"]",
        "version_pattern = '(?P<v>[0-9]+)'",
        "checks = [[\"{python}\", \"{source}\", \"{{x}}\"]]",
        "assets = [\"x-{version:}.zip\", \"x-{tag}.zip\"]\nbuild = [[\"make\"]]",
    ] {
        parsed(&release_with(change)).unwrap_or_else(|error| panic!("{change}: {error}"));
    }
    let hosted = parsed(&release_with(HOSTED))
        .expect("valid")
        .release
        .expect("declared");
    assert_eq!(hosted.publisher, Publisher::GithubActions);
    assert!(
        hosted.require_provenance,
        "hosted publication defaults to provenance"
    );
    assert_eq!(hosted.required_jobs, ["build"]);
}

#[test]
fn format_markup_answers_as_the_reference_does() {
    // Python's string.Formatter().parse for each text: (literal, field, spec,
    // conversion) per item, or its error.
    type Item = (
        &'static str,
        Option<(&'static str, &'static str, Option<char>)>,
    );
    let cases: &[(&str, std::result::Result<&[Item], &str>)] = &[
        (
            "a-{version}.zip",
            Ok(&[("a-", Some(("version", "", None))), (".zip", None)]),
        ),
        (
            "a-{version:}.zip",
            Ok(&[("a-", Some(("version", "", None))), (".zip", None)]),
        ),
        (
            "a-{version!r}.zip",
            Ok(&[("a-", Some(("version", "", Some('r')))), (".zip", None)]),
        ),
        (
            "a-{}.zip",
            Ok(&[("a-", Some(("", "", None))), (".zip", None)]),
        ),
        (
            "a-{{version}}.zip",
            Ok(&[("a-{", None), ("version}", None), (".zip", None)]),
        ),
        (
            "a-{version[0]}.zip",
            Ok(&[("a-", Some(("version[0]", "", None))), (".zip", None)]),
        ),
        (
            "a-{version:{tag}}.zip",
            Ok(&[("a-", Some(("version", "{tag}", None))), (".zip", None)]),
        ),
        ("{{", Ok(&[("{", None)])),
        ("a}}b{{c", Ok(&[("a}", None), ("b{", None), ("c", None)])),
        ("a-{version:x}", Ok(&[("a-", Some(("version", "x", None)))])),
        ("a-}.zip", Err("Single '}' encountered in format string")),
        ("a-{", Err("Single '{' encountered in format string")),
        ("a-{.zip", Err("expected '}' before end of string")),
        (
            "a-{version!",
            Err("end of string while looking for conversion specifier"),
        ),
        ("a-{version!r", Err("unmatched '{' in format spec")),
        (
            "a-{version!rx}",
            Err("expected ':' after conversion specifier"),
        ),
        ("a-{ver{sion}", Err("unexpected '{' in field name")),
        ("a-{version[}.zip", Err("expected '}' before end of string")),
    ];
    for (text, expected) in cases {
        let mut items = Vec::new();
        let answer = format_markup(text, |literal, field| {
            items.push((
                literal.to_owned(),
                field.map(|field| {
                    (
                        field.name.to_owned(),
                        field.spec.to_owned(),
                        field.conversion,
                    )
                }),
            ));
            Ok(())
        });
        match expected {
            Ok(expected) => {
                assert_eq!(answer, Ok(()), "{text}");
                let expected: Vec<_> = expected
                    .iter()
                    .map(|(literal, field)| {
                        (
                            (*literal).to_owned(),
                            field.map(|(name, spec, conversion)| {
                                (name.to_owned(), spec.to_owned(), conversion)
                            }),
                        )
                    })
                    .collect();
                assert_eq!(items, expected, "{text}");
            }
            Err(message) => assert_eq!(answer, Err((*message).to_owned()), "{text}"),
        }
    }
}

#[test]
fn version_patterns_adopters_use_compile_and_find_the_version() {
    let cases = [
        (r"^([0-9]+\.[0-9]+\.[0-9]+)$", "1.2.3\n"),
        (
            r"\A[\s\S]*?^## \[([0-9]+\.[0-9]+\.[0-9]+)\]",
            "# Changelog\n\nNotable changes.\n\n## [1.2.3] - 2026-01-02\n\n- A fix.\n\n## [1.2.2]\n",
        ),
        (
            r"<Version>([0-9]+\.[0-9]+\.[0-9]+)</Version>",
            "<Project Sdk=\"Microsoft.NET.Sdk\">\n  <PropertyGroup>\n    \
             <Version>1.2.3</Version>\n  </PropertyGroup>\n</Project>\n",
        ),
    ];
    for (pattern, text) in cases {
        let release = parsed(&release_with(&format!("version_pattern = '{pattern}'")))
            .unwrap_or_else(|error| panic!("{pattern}: {error}"))
            .release
            .expect("declared");
        let found = release
            .version_regex
            .captures(text)
            .and_then(|captures| captures.get(1))
            .map(|group| group.as_str());
        assert_eq!(found, Some("1.2.3"), "{pattern}");
    }
}

#[test]
fn version_patterns_the_syntax_lacks_are_refused_without_printing_them() {
    let cases = [
        (r"(?<=v)([0-9.]+)", Some("look-around")),
        (r"([0-9.]+)(?=\n)", Some("look-around")),
        (r"(v)([0-9.]+)\1", Some("backreferences are not supported")),
        (r"(?>([0-9.]+))", None),
        (r"(?(1)a|([0-9.]+))", None),
        (r"(?a)(\w+)", Some("unrecognized flag")),
    ];
    for (pattern, construct) in cases {
        let message = refusal(&release_with(&format!("version_pattern = '{pattern}'")));
        assert!(
            message.starts_with("invalid release.version_pattern: "),
            "{pattern}: {message}"
        );
        assert!(message.contains(" at position "), "{pattern}: {message}");
        assert!(!message.contains(pattern), "{pattern}: {message}");
        if let Some(construct) = construct {
            assert!(message.contains(construct), "{pattern}: {message}");
        }
    }
}

#[test]
fn an_expression_error_gives_the_character_position() {
    let error = compile_expression("é(?<=x)", false).expect_err("look-around");
    assert!(error.ends_with(" at position 1"), "{error}");
}

#[test]
fn changelog_settings_load_and_refuse_as_the_reference_does() {
    let changelog = parsed(
        "[changelog]\nprofile = \"strict\"\nfirst_version = \"v1.0.0-rc.1+build.5\"\n\
         units = \"first-parent\"\n[changelog.generator]\nengine = \"git-cliff\"\n",
    )
    .expect("valid")
    .changelog;
    assert_eq!(
        changelog,
        Changelog {
            profile: Some(ChangelogProfile::Strict),
            first_version: Some("v1.0.0-rc.1+build.5".into()),
            generator: Some(GeneratorEngine::GitCliff),
            units: ChangelogUnits::FirstParent,
        }
    );
    let cases = [
        ("changelog = 1\n", "[changelog] must be a table"),
        ("[changelog]\nprofile = 1\n", "profile must be a string"),
        (
            "[changelog]\nprofile = \"keep-a-changelog\"\n",
            "changelog.profile must be one of: conventional-changelog, strict",
        ),
        (
            "[changelog]\nfirst_version = \"1.0\"\n",
            "changelog.first_version must be a SemVer version or tag",
        ),
        (
            "[changelog]\nunits = \"merges\"\n",
            "changelog.units must be one of: commits, first-parent",
        ),
        (
            "[changelog]\ngenerator = \"git-cliff\"\n",
            "[changelog.generator] must be a table",
        ),
        (
            "[changelog.generator]\nengine = \"cliff\"\n",
            "changelog.generator.engine must be one of: git-cliff",
        ),
    ];
    for (text, expected) in cases {
        assert_eq!(refusal(text), expected, "{text}");
    }
    assert!(refusal("[changelog.generator]\n").starts_with("[changelog.generator] needs engine"));
}

#[test]
fn semver_versions_are_recognised_as_the_reference_recognises_them() {
    for version in [
        "0.0.0",
        "1.2.3",
        "v1.2.3",
        "V10.20.30",
        "1.0.0-alpha.1",
        "1.0.0-0a",
        "1.0.0+001",
    ] {
        assert!(is_version(version), "{version}");
    }
    for version in [
        "1.2",
        "01.2.3",
        "1.2.3-01",
        "1.2.3-",
        "1.2.3+",
        "1.2.3-a..b",
        "v",
        "va1.2.3",
        " 1.2.3",
        "1.2.3-é",
    ] {
        assert!(!is_version(version), "{version}");
    }
}

#[test]
fn a_missing_or_unreadable_file_is_refused_and_named() {
    let directory = tempfile::tempdir().expect("scratch");
    let error = load(directory.path()).expect_err("missing");
    assert_eq!(
        error.to_string(),
        format!("relkit.toml is missing from {}", directory.path().display())
    );
    std::fs::write(
        directory.path().join(CONFIG_NAME),
        b"[exposure]\r\nexclude = [\"a\"]\r\n",
    )
    .expect("write");
    assert_eq!(
        load(directory.path()).expect("CRLF").exposure.exclude,
        ["a"]
    );
    std::fs::write(directory.path().join(CONFIG_NAME), b"[exposure]\n\xff\n").expect("write");
    let error = load(directory.path()).expect_err("not UTF-8").to_string();
    assert!(
        error.starts_with("relkit.toml could not be read: "),
        "{error}"
    );
}

#[test]
fn a_toml_error_names_its_line_and_column_without_quoting_the_text() {
    let error = parse_toml("version = 1\nsecret_marker = [\"Someservice\n").expect_err("invalid");
    assert!(error.contains("(at line 2, column "), "{error}");
    assert!(!error.contains("Someservice"), "{error}");
}
