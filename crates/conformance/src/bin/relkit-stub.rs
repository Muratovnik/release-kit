//! A wrong relkit, for the suite's own control: a gate that passes everything.
//!
//! It answers every command with a well-formed passing envelope (exit 0, status `ok`,
//! worktree scope, no engine run), the most dangerous wrong answer a gate can give.
//! A suite that passes a case expecting a finding against this executable checks
//! nothing.

use std::process::ExitCode;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let root = std::env::current_dir()
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    let summary = "relkit audit: pass (exit 0, 0.0s)";
    if arguments.iter().any(|argument| argument == "--json") {
        let envelope = serde_json::json!({
            "schema_version": 1,
            "tool_version": "0.0.0",
            "command": ["audit"],
            "root": root,
            "status": "ok",
            "exit_code": 0,
            "data": {"scope": "worktree", "engines": {"betterleaks": null, "lychee": null}},
            "errors": [],
            "warnings": [],
            "next_action": null,
        });
        println!("{envelope}");
        eprintln!("{summary}");
    } else {
        println!("relkit audit: passed");
        println!("{summary}");
    }
    ExitCode::SUCCESS
}
