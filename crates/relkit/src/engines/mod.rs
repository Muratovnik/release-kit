//! Pinned external engines: provisioning, verification and their runs.

pub mod download;
pub mod provision;
mod regex_cache;
pub mod run;
pub mod snapshot;
pub(crate) mod unpack;

/// An engine relkit runs at a pinned version, and the official release archives it is
/// provisioned from.
pub struct Pin {
    /// The name `--version --json` reports it under, and its executable's name.
    pub name: &'static str,
    pub version: &'static str,
    /// The GitHub repository that publishes the release.
    pub repository: &'static str,
    /// The release's tag.
    pub release: &'static str,
    pub assets: &'static [Asset],
    /// Executable digests of builds an earlier release pinned for this version. A cache
    /// still holding one under the executable's name has it replaced from the pinned
    /// archive; any other mismatch is refused as before.
    pub superseded: &'static [&'static str],
}

/// One platform's release archive and the digests it is checked against.
pub struct Asset {
    /// The operating system and architecture, as `darwin`, `linux` or `windows` and
    /// `arm64` or `x64`.
    pub platform: (&'static str, &'static str),
    pub filename: &'static str,
    pub sha256: &'static str,
    /// The executable's own digest, pinned beside the archive's: a stated expectation,
    /// not one derived from the artefact under test.
    pub executable_sha256: &'static str,
}

impl Pin {
    /// The executable's file name on this platform.
    pub fn executable(&self) -> String {
        format!("{}{}", self.name, std::env::consts::EXE_SUFFIX)
    }

    /// The archive for `platform`, when the release publishes one.
    pub fn asset(&self, platform: (&str, &str)) -> Option<&Asset> {
        self.assets.iter().find(|asset| asset.platform == platform)
    }

    /// The path of `asset` below a release host: `/<repository>/releases/download/...`.
    pub fn asset_path(&self, asset: &Asset) -> String {
        format!(
            "/{}/releases/download/{}/{}",
            self.repository, self.release, asset.filename
        )
    }
}

/// The platform relkit runs on, in the names the pins use.
pub fn platform() -> (&'static str, &'static str) {
    let system = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    let architecture = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    };
    (system, architecture)
}

const fn asset(
    platform: (&'static str, &'static str),
    filename: &'static str,
    sha256: &'static str,
    executable_sha256: &'static str,
) -> Asset {
    Asset {
        platform,
        filename,
        sha256,
        executable_sha256,
    }
}

pub const BETTERLEAKS: Pin = Pin {
    name: "betterleaks",
    version: "1.8.1",
    repository: "betterleaks/betterleaks",
    release: "v1.8.1",
    assets: &[
        asset(
            ("darwin", "arm64"),
            "betterleaks_1.8.1_darwin_arm64.tar.gz",
            "8e80f33b5f2a7426b390347b9fd466033723cb94b6bdffa7572632e2eaec964e",
            "a4808e33f9e9a405198dd7196496a5777023ae1f03eac59ecf24b3e787e344d2",
        ),
        asset(
            ("darwin", "x64"),
            "betterleaks_1.8.1_darwin_x64.tar.gz",
            "6abc37df76f881cffae406aa2cec72bea6e6ae64b4e771b3ed21b4aac472ed10",
            "d0aa388e456ca3eec1bc2d136fe1ac61e29d0a672dffca9f5dcd0e354fd8b959",
        ),
        asset(
            ("linux", "arm64"),
            "betterleaks_1.8.1_linux_arm64.tar.gz",
            "bbb578b12a2f65d7082ab436abf37724232bc71d8a078e3c41336574420f1b48",
            "1d5e40e7ea9070393744a34f0334c435edda1a230989974734fda96fe987001b",
        ),
        asset(
            ("linux", "x64"),
            "betterleaks_1.8.1_linux_x64.tar.gz",
            "efa407244e1ea8e35f582b8a42becdeac08bdead04f68eb752adda722d583c2a",
            "380a770d9ea9215e7d3b964246a72d8698b2975496addef2627d0e82b174a1f8",
        ),
        asset(
            ("windows", "arm64"),
            "betterleaks_1.8.1_windows_arm64.zip",
            "aa12beb9ce1f6a911da91e1d0d8a72d7e68daf56a52a53f930038fd81f10f0ba",
            "b4b4d88ab5cc3942a10fe85f27c9443a3c6319c2963670d2afb438e36ff915fc",
        ),
        asset(
            ("windows", "x64"),
            "betterleaks_1.8.1_windows_x64.zip",
            "94310d028285a1bcce7f160bc19eb62f87de6460c95bfd4319151ef5b501ed3f",
            "727820f1a9f9264319cc50458b99f01acbb93e93df7a39b8eaa2715a7b1aaed5",
        ),
    ],
    superseded: &[],
};

pub const LYCHEE: Pin = Pin {
    name: "lychee",
    version: "0.24.2",
    repository: "lycheeverse/lychee",
    release: "lychee-v0.24.2",
    assets: &[
        asset(
            ("darwin", "arm64"),
            "lychee-aarch64-apple-darwin.tar.gz",
            "c9d3740ea2d891854d37116c9fba840f37b6e7c89d330e7db84ac333631c4977",
            "af111b5890746a863e60b4929720ab383337843ed15b701515871aa6e8817c2b",
        ),
        asset(
            ("darwin", "x64"),
            "lychee-x86_64-apple-darwin.tar.gz",
            "887503a9cff667d322b8d0892b40bf49976eb9507af8483220a3706cdad55978",
            "db236f940ad0dbe02b8c3e12ac0f7b7dcae15be02bb5fb1868def5026b5e01e7",
        ),
        asset(
            ("linux", "arm64"),
            "lychee-aarch64-unknown-linux-gnu.tar.gz",
            "91a7bd65685da41b90ccb9bc867a3d649a7818042dae04ff405e55a25bddee4c",
            "7674d743f60997b0f2c6d6dbf4e02b50b311d8fe6c0051b11ad085c3f244e98a",
        ),
        // The static musl build: this release's glibc build for x64 needs glibc 2.39,
        // and relkit's Linux builds run from glibc 2.35.
        asset(
            ("linux", "x64"),
            "lychee-x86_64-unknown-linux-musl.tar.gz",
            "73657a111819a30c47c08352896796f23d64e4eb2b3ed39b6d32149241566fc5",
            "5c44b077feb43359fb7ad0fd60452e33e1ed8a7bfdbfe6fdad029a020252943b",
        ),
        asset(
            ("windows", "x64"),
            "lychee-x86_64-pc-windows-msvc.zip",
            "32975d1493ee1a975d6bb41e4fb56fe419cb442ded628bb772ba2e614acfacad",
            "2d15a3f78ac680103720b0c59667dc6f1da7de35f7e9c95171bdf4b76fb6829b",
        ),
    ], // The glibc build for Linux x64, which earlier releases unpacked here.
    superseded: &["87e6e75195df5753f08c53b5c0a13694b8328edd8df009914ae9e29b5000162d"],
};

/// The changelog generator `notes --draft` runs.
pub const GIT_CLIFF: Pin = Pin {
    name: "git-cliff",
    version: "2.14.1",
    repository: "orhun/git-cliff",
    release: "v2.14.1",
    assets: &[
        asset(
            ("darwin", "arm64"),
            "git-cliff-2.14.1-aarch64-apple-darwin.tar.gz",
            "2e2d1f60963aa6a201dbd21df14d7f44025328b8bb33437695f15a516598615a",
            "ffdf813143f2fb2a6483757709d205f8d64d076147f23f76a9c31e779404c56d",
        ),
        asset(
            ("darwin", "x64"),
            "git-cliff-2.14.1-x86_64-apple-darwin.tar.gz",
            "d1ca51bfd8b8c2a09434532bdb85bab50179b7c0bde2378aa48f3c1a7dc2fd36",
            "6452417f0df5ab338bc495aa2ab04c1ceab3484653dc07cdacc56540f72ffc34",
        ),
        asset(
            ("linux", "arm64"),
            "git-cliff-2.14.1-aarch64-unknown-linux-gnu.tar.gz",
            "e99dc84135c6bc27aefc9d8226f7297119ed6750a32f45418f4587bc6cb260d8",
            "e7028083454546d5fefa77a509b62f96337a95495c102dbe0ebd5231658cb032",
        ),
        asset(
            ("linux", "x64"),
            "git-cliff-2.14.1-x86_64-unknown-linux-gnu.tar.gz",
            "dfe9bef0c7a00d05fafe78e6e591a1a280d39dd495b8066764db0a559acde67f",
            "dc44176fa67b3ee0382a05f9f309ececa301ea8012062bb523be431d5f74605a",
        ),
        // git-cliff publishes a native Windows arm64 build, which Lychee does not.
        asset(
            ("windows", "arm64"),
            "git-cliff-2.14.1-aarch64-pc-windows-msvc.zip",
            "6769ff0f5d65d1892ff8a3711ac76b78bf0c13eb124a80bc04147f6cffc03d0c",
            "5604cde53da10888775085c5271ff5e29b05d08c52b246363ce87beb1cd68baf",
        ),
        asset(
            ("windows", "x64"),
            "git-cliff-2.14.1-x86_64-pc-windows-msvc.zip",
            "791aa263079aa7894e24d4e2f8e978aa6214e9dd9dbf04f79ae5f3565758f1a1",
            "a1a3da09d147d82fe4f3253e2788a82674fc6f0d33e0bac3b339da2b2474c1b7",
        ),
    ],
    superseded: &[],
};

/// Every pinned engine, in the order `--version --json` lists them.
pub const PINS: [Pin; 3] = [BETTERLEAKS, LYCHEE, GIT_CLIFF];
