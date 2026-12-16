//! The program the wrapper suite packs as the pinned relkit: it reports how it was run,
//! so a case can tell that a wrapper ran exactly the cache entry, with its arguments,
//! input and exit code passed through.
//!
//! Standard output is one JSON line: `args`, the arguments as received; `exe`, the path
//! it runs from; `cwd`, its working directory; `stdin`, the byte count for
//! `--read-stdin`, else null. WRAPPED_RELKIT_BULK adds a large line on standard
//! error and a large JSON field to fill both pipes before either closes.
//! Standard error says `wrapped relkit ran`. It exits with
//! `WRAPPED_RELKIT_EXIT`, 0 when that is not set.

use std::io::Read;
use std::process::ExitCode;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let stdin = (arguments.first().map(String::as_str) == Some("--read-stdin")).then(|| {
        let mut bytes = Vec::new();
        std::io::stdin()
            .read_to_end(&mut bytes)
            .map(|_| bytes.len())
            .unwrap_or(0)
    });
    let executable = std::env::current_exe()
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    let bulk = std::env::var_os("WRAPPED_RELKIT_BULK").map(|_| "x".repeat(131_072));
    if let Some(text) = &bulk {
        eprintln!("{text} end of diagnostic");
    }
    println!(
        "{}",
        serde_json::json!({
            "args": arguments, "exe": executable, "stdin": stdin,
            "cwd": std::env::current_dir().ok(),
            "bulk": bulk,
        })
    );
    eprintln!("wrapped relkit ran");
    let code = std::env::var("WRAPPED_RELKIT_EXIT")
        .ok()
        .and_then(|value| value.parse::<u8>().ok())
        .unwrap_or(0);
    ExitCode::from(code)
}
