"""Write the hooks the cases install, as the Python reference's `relkit protect install`
writes them. Run from anywhere, with the interpreter of the check:

    python crates/conformance/guards/regenerate.py

The pins are those of a fixture with `relkit.toml`, the projection and no secret policy;
the suite expands each `${sha256:PATH}` from the fixture when it writes the hook.
"""

from __future__ import annotations

import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
sys.path.insert(0, str(ROOT / "src"))

from releasekit import protection

PINS = {
    "relkit.toml": "${sha256:relkit.toml}",
    ".github/relkit.pyz": "${sha256:.github/relkit.pyz}",
    ".betterleaks.toml": protection.ABSENT,
}

GUARDS = {
    # The template `protect install` writes.
    "pre-push": protection.hook_content(ROOT, digests=PINS),
    # The previous template, still accepted as intact by the reference.
    "pre-push-v2": protection._hook_v2(repr(PINS)),
    "commit-msg": protection.commit_hook_content(),
}

for name, content in GUARDS.items():
    (HERE / name).write_bytes(content.encode("utf-8"))
