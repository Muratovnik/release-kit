"""Provision the pinned external engines this checkout's checks need.

Downloads the official archive of every tool `releasekit.toolchain` pins, for this
platform, verifies it against its pin and leaves it in the cache relkit uses for this
repository: `RELKIT_CACHE_DIR` when set (an external path needs
`RELKIT_APPROVED_EXTERNAL_CACHE` naming it), else the ignored `.cache/release-kit/`.
The conformance suite's engine cases copy their archives from there. A verified cache
is reused, so a second run downloads nothing.
"""

from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))
from releasekit import storage, toolchain


def main() -> int:
    for name in toolchain.TOOLS:
        try:
            executable = toolchain.resolve(name, root=ROOT, allow_download=True)
        except (toolchain.ToolchainError, storage.StorageError) as error:
            print(f"provision_engines: {name}: {error}", file=sys.stderr, flush=True)
            return 1
        print(executable, flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
