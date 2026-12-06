# Minimal audit policy

These are the exact files used by the [CLI quick start](../../README.md#first-check-in-an-existing-project).
Copy `relkit.toml` to the target Git root and merge `.cache/` into its `.gitignore`; do
not overwrite an existing policy or ignore file blindly. `.betterleaks.toml` is optional:
without it Betterleaks scans with its maintained default rules, which is what this file
selects explicitly. Copy it only to have a place to pin `betterleaksMinVersion` or add a
narrow allowlist. For a project that also drafts release notes, see
[examples/minimal](../minimal/relkit.toml).
To pin the relkit the project's hooks and CI run, see
[pinning a new repository](../../docs/updates.md#pinning-a-new-repository).
Before the first audit, create the ignored directory explicitly, in a POSIX shell:

```sh
mkdir -p .cache
```

or in PowerShell:

```powershell
New-Item -ItemType Directory -Force .cache
```

Both native scanners stay enabled. No private policy, Git hook or release
configuration is required. Run from the target project's root, not
from this examples directory. The release's candidate smoke copies these same files
into a disposable adopter and audits its worktree with and without a synthetic
credential.
