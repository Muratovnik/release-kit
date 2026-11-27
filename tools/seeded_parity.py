"""Seed copies of real repositories with findings and compare two relkit audits of them.

Agreement of two implementations on clean trees says little about agreement on
findings. This copies each named repository, puts violations of every kind the tree
audit reports into the copy, and runs `relkit-parity` in tree mode on the copies:

    python tools/seeded_parity.py --left REFERENCE --right RELKIT --parity RELKIT_PARITY \\
        --work DIR [--cache DIR] REPOSITORY...

Each repository is only read: `git clone --no-hardlinks` copies it below `--work`. The
copy is then changed in its working tree and index, never committed:

- what the right side does not carry yet is taken out, so the comparison covers what
  both carry: tracked archives, Git bundles, Git LFS pointers and submodules are
  removed, and the `[exposure]` keys of the baseline, exclusions, required ignores,
  provenance, hosted CI and PNG metadata are dropped from `relkit.toml`;
- a provider is declared, and the copy's local `releasekit.privateRoot` names a
  synthetic owner policy written below `--work`;
- the seeds are written and staged, one left unstaged as an untracked candidate.

Every seed value is invented. The seeds of the attribution, planning and observation
rules are written into every copy; they are findings only where the copy's
`relkit.toml` switches the rule on, which is also what is compared.

Besides what `relkit-parity` compares, this compares the order and the detail of
`data.exposure.new` and the order of the error messages, which `relkit-parity`
reduces to multisets, and it checks that the left side reports every seed, so a seed
that stopped firing is visible. The `--owner` pair is expected to differ while the
right side refuses `--owner` as not implemented yet; its fallback without `--owner` is
the comparison. The result is in `--work/seeded-summary.json`; exit 0 when everything
agrees, 1 when anything differs, 2 when the run could not be made.

The inputs below are spelled with the tokens of `tools/python_tables.py`, so this file
is not a finding of this repository's own audit.
"""

from __future__ import annotations

import argparse
import io
import json
import os
import re
import subprocess
import sys
import tomllib
import zipfile
from collections.abc import Sequence
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))

from releasekit.exposure import audit, rules

TOKENS = {"%S%": "/", "%B%": "\\", "%_%": ""}


def spell(text: str) -> str:
    """An input spelled with tokens: `%S%` a slash, `%B%` a backslash, `%_%` nothing."""
    for token, value in TOKENS.items():
        text = text.replace(token, value)
    return text


SEED = "seeded-parity"
VALUES = ("Quillmoor Vantage", "zentrovale")
WORKFLOW = "Someflow"
PROVIDER = "Someservice"
PROVIDER_SURFACES = (f"{SEED}/providers/*",)
OWNER_TOML = """version = 1
owner_workflows = ["Someflow"]

[[patterns]]
name = "seeded-account"
kind = "personal-data"
expression = '\\bacct_[0-9]{5}\\b'

[[patterns]]
name = "seeded-observation"
kind = "machine-observation"
expression = "(?i)seen on the build box"
"""

# The `[exposure]` keys the right side reads but does not apply yet.
NOT_CARRIED_KEYS = (
    "baseline",
    "exclude",
    "required_ignores",
    "provenance",
    "provenance_required",
    "hosted_ci",
    "forbid_png_metadata",
)
# Kinds a seed carries only where `relkit.toml` switches their rule on.
SWITCHED = {
    rules.AI_ATTRIBUTION: "forbid_ai_attribution",
    rules.INTERNAL_PLANNING: "forbid_internal_planning",
}
BUILTIN_OBSERVATION = "builtin-" + rules.MACHINE_OBSERVATION

FILLER_LINE = "row,{n:07d},value-abc,the quick brown fox,%S%usr%S%share%S%doc\n"


def large(lines: int, inserts: dict[int, str]) -> str:
    """Filler of `lines` rows with seed lines at the given row numbers."""
    filler = spell(FILLER_LINE)
    parts = []
    for number in range(lines):
        if number in inserts:
            parts.append(spell(inserts[number]) + "\n")
        parts.append(filler.format(n=number))
    return "".join(parts)


def seeds() -> list[tuple[str, bytes, tuple[str, ...] | None]]:
    """Every seed: its path, its bytes and the kinds the left side must report there.

    The non-ASCII traps carry no expectation (None): what the reference reports there
    is what the comparison holds the other side to.

    `BUILTIN_OBSERVATION` stands for the builtin observation rule, which reports
    `machine-observation` only where it is switched on.
    """
    pd, ov, pv = rules.PERSONAL_DATA, rules.MACHINE_OBSERVATION, rules.DECLARED_NAME
    ow = rules.OWNER_WORKFLOW
    hd, er, fk, ps = (
        rules.HOME_DIRECTORY,
        rules.ESCAPES_REPOSITORY,
        rules.FORBIDDEN_KIND,
        rules.PROVIDER_SURFACE,
    )
    ai, ip = rules.AI_ATTRIBUTION, rules.INTERNAL_PLANNING
    many = (
        "# Seeded notes\n"
        "Ask Quillmoor Vantage before the release.\n"
        "The job runs through Someflow every night.\n"
        "Account acct_12345 pays for it.\n"
        "It was seen on the build box last week.\n"
        "Measured on this work%_%station today.\n"
        "Tracked in ca%_%rd #4321.\n"
        "Co-Authored-By: Clau%_%de <bot@example.invalid>\n"
        "Logs live in C:%B%Users%B%someone%B%AppData%B%x.\n"
        "Someservice supplies the records.\n"
    )
    observed_only = "It was seen on the build box.\nMeasured on this work%_%station today.\n"
    settings = (
        '{"cwd": "%S%home%S%someone%S%src",\n'
        ' "tool": "C:%B%%B%Users%B%%B%someone%B%%B%tool.exe",\n'
        ' "script": "..%S%..%S%..%S%outside%S%run.sh"}\n'
    )
    build = (
        "#!%S%bin%S%sh\n"
        "bash ${PROJECT_DIR}%S%..%S%neighbour%S%build.sh\n"
        "cd %S%home%S%runner%S%work\n"
    )
    up = "cd ..%S%..%S%..%S%elsewhere\n"
    entries: list[tuple[str, str | bytes, tuple[str, ...] | None]] = [
        (f"{SEED}/many.md", many, (pv, ow, pd, ov, BUILTIN_OBSERVATION, ip, ai, hd, ps)),
        (f"{SEED}/observed.md", observed_only, (ov, BUILTIN_OBSERVATION)),
        (f"{SEED}/wrapped.md", "Please write to Quillmoor\n    Vantage for the key.\n", (pv,)),
        (f"{SEED}/shouted.md", "QUILLMOOR  vantage again\n", (pv,)),
        (
            f"{SEED}/utf16-note.txt",
            "Owner note: zentrovale is the codename.\n".encode("utf-16-le"),
            (pv,),
        ),
        (f"{SEED}/zentrovale/README.txt", "Nothing private in the text.\n", (pv,)),
        (f"{SEED}/someflow-runbook.txt", "Plain words.\n", (ow,)),
        (f"{SEED}/zentrovale/Someflow.log", "cwd=%S%home%S%someone%S%x\n", (pv, ow, fk, hd)),
        (f"{SEED}/settings.json", settings, (hd, er)),
        (f"{SEED}/scripts/build.sh", build, (er,)),
        (f"{SEED}/scripts/up.sh", up, (er,)),
        (f"{SEED}/server.log", "started\n", (fk,)),
        (f"{SEED}/keys/client.PEM", "not a key\n", (fk,)),
        (f"{SEED}/src/someservice_client.py", "# Talks to the provider.\n", (ps,)),
        (f"{SEED}/src/provider_text.py", "# Talks to Someservice.\n", (ps,)),
        (f"{SEED}/providers/someservice.md", "Someservice is allowed here.\n", ()),
        (f"{SEED}/blob.bin", b"\x00\xff\x01\x02id=zentrovale;\x00\xfe\x02", (pv,)),
        (f"{SEED}/traps/fullwidth.txt", "\uff31\uff55\uff49\uff4c\uff4cmoor \uff36antage\n", None),
        (f"{SEED}/traps/zero-width.txt", "zentro\u200bvale and Some\u200dflow\n", None),
        (f"{SEED}/traps/long-s.txt", "Some\u017fervice and \u212aelvin\n", None),
        (f"{SEED}/traps/dotted.txt", "QU\u0130LLMOOR VANTAGE and z\u0131ntrovale\n", None),
        (f"{SEED}/traps/line-separator.md", "Quillmoor\u2028Vantage and zentrovale\u2029\n", None),
        (f"{SEED}/traps/arabic-digits.md", "acct_\u0661\u0662\u0663\u0664\u0665\n", None),
        (f"{SEED}/traps/final-sigma.md", "\u03a3\u039f\u03a3 Someflow\u03c2\n", None),
        (
            f"{SEED}/large-data.csv",
            large(
                60000,
                {
                    0: "C:%B%Users%B%someone%B%start",
                    30000: "middle Quillmoor Vantage row",
                    30001: "# Generated by Co%_%dex",
                    59998: "<!-%_%- kb:seeded-anchor -->",
                    59999: "acct_54321 = ..%S%..%S%..%S%..%S%up%S%x",
                },
            ),
            (hd, pv, ai, ip, pd, er),
        ),
        (
            f"{SEED}/big/second.json",
            large(30000, {29999: "%S%root%S%secret-place and zentrovale"}),
            (hd, pv),
        ),
    ]
    small = (
        ("Quillmoor Vantage", pv),
        ("via Someflow", ow),
        ("acct_00042", pd),
        ("%S%home%S%someone%S%y", hd),
        ("ca%_%rd: 77", ip),
        ("Someservice", ps),
    )
    for number in range(18):
        line, kind = small[number % len(small)]
        entries.append((f"{SEED}/small/n{number:02d}.txt", line + "\n", (kind,)))
    return [
        (path, body if isinstance(body, bytes) else spell(body).encode("utf-8"), kinds)
        for path, body, kinds in entries
    ]


UNTRACKED = (f"{SEED}/untracked-note.md", "Quillmoor Vantage, not yet added.\n")


# --------------------------------------------------------------------------- copies


def git(directory: Path, *arguments: str, check: bool = True) -> str:
    completed = subprocess.run(
        ["git", "--no-optional-locks", *arguments],
        cwd=directory,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        check=False,
    )
    if check and completed.returncode != 0:
        raise SystemExit(f"git {' '.join(arguments)} in {directory}: {completed.stderr.strip()}")
    return completed.stdout


def not_carried(copy: Path) -> list[str]:
    """Remove what the right side does not inspect yet; return what was removed."""
    removed = []
    for line in git(copy, "ls-files", "-s", "-z").split("\0"):
        if not line:
            continue
        meta, relative = line.split("\t", 1)
        mode = meta.split()[0]
        path = copy / relative
        if mode == "160000":
            git(copy, "rm", "-q", "--cached", "--", relative)
            removed.append(f"{relative} (submodule)")
            continue
        if mode == "120000" or not path.is_file():
            continue
        payload = path.read_bytes()
        reason = ""
        if zipfile.is_zipfile(io.BytesIO(payload)):
            reason = "ZIP archive"
        elif audit._external_payload_details(relative, payload):
            reason = "content the audit does not open"
        if reason:
            git(copy, "rm", "-q", "--", relative)
            removed.append(f"{relative} ({reason})")
    return removed


HEADER = re.compile(r"^\[\[?\s*([A-Za-z0-9_.\"' -]+?)\s*\]\]?\s*(?:#.*)?$")


def toml_value(value: object) -> str:
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, str):
        return json.dumps(value, ensure_ascii=False)
    if isinstance(value, list):
        return "[" + ", ".join(toml_value(item) for item in value) + "]"
    raise SystemExit(f"relkit.toml: cannot write {value!r}")


def rewrite_config(copy: Path) -> tuple[dict[str, object], list[str]]:
    """Keep what both sides apply, declare the provider; return the exposure and drops."""
    path = copy / "relkit.toml"
    source = path.read_text("utf-8") if path.exists() else ""
    original = tomllib.loads(source)
    exposure = dict(original.get("exposure", {}))
    dropped = [key for key in NOT_CARRIED_KEYS if key in exposure]
    for key in dropped:
        del exposure[key]
    providers = dict(exposure.pop("providers", {}))
    providers[PROVIDER] = {
        "role": "product-data-provider",
        "allowed_surfaces": list(PROVIDER_SURFACES),
    }
    kept = []
    skipping = False
    for line in source.splitlines():
        header = HEADER.match(line)
        if header:
            name = header.group(1).strip().strip("\"'")
            skipping = name == "exposure" or name.startswith("exposure.")
        if not skipping:
            kept.append(line)
    lines = [*kept, "", "[exposure]"]
    lines += [f"{key} = {toml_value(value)}" for key, value in exposure.items()]
    for name, table in providers.items():
        lines.append(f"[exposure.providers.{json.dumps(name)}]")
        lines += [f"{key} = {toml_value(value)}" for key, value in table.items()]
    written = "\n".join(lines) + "\n"
    rewritten = tomllib.loads(written)
    for key in set(original) | set(rewritten):
        if key != "exposure" and original.get(key) != rewritten.get(key):
            raise SystemExit(f"{path}: rewriting [exposure] changed [{key}]")
    path.write_bytes(written.encode("utf-8"))
    exposure["providers"] = providers
    return exposure, dropped


def write_policy(work: Path) -> Path:
    private = work / "policy"
    private.mkdir(parents=True, exist_ok=True)
    (private / ".publication-private-values").write_bytes(
        ("# invented values\n" + "\n".join(VALUES) + "\n").encode("utf-8")
    )
    (private / ".publication-owner.toml").write_bytes(OWNER_TOML.encode("utf-8"))
    return private


def expected_kinds(kinds: Sequence[str] | None, exposure: dict[str, object]) -> list[str] | None:
    if kinds is None:
        return None
    found = set()
    for kind in kinds:
        if kind == BUILTIN_OBSERVATION:
            if exposure.get("forbid_machine_observations"):
                found.add(rules.MACHINE_OBSERVATION)
        elif kind in SWITCHED:
            if exposure.get(SWITCHED[kind]):
                found.add(kind)
        else:
            found.add(kind)
    return sorted(found)


def prepare(source: Path, copy: Path, private: Path) -> dict[str, object]:
    if copy.exists():
        raise SystemExit(f"{copy} exists; name a new --work directory")
    copy.parent.mkdir(parents=True, exist_ok=True)
    git(copy.parent, "clone", "-q", "--no-hardlinks", str(source), str(copy))
    removed = not_carried(copy)
    exposure, dropped = rewrite_config(copy)
    git(copy, "config", "releasekit.privateRoot", str(private))
    expected: dict[str, list[str] | None] = {}
    for relative, payload, kinds in seeds():
        target = copy / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(payload)
        expected[relative] = expected_kinds(kinds, exposure)
    # Forced: a copy's ignore rules must not keep a seed out of the inventory.
    git(copy, "add", "-f", "--", "relkit.toml", *expected)
    untracked, body = UNTRACKED
    (copy / untracked).write_bytes(spell(body).encode("utf-8"))
    expected[untracked] = [rules.DECLARED_NAME]
    return {
        "source_head": git(source, "rev-parse", "--short", "HEAD").strip(),
        "removed": removed,
        "dropped_keys": dropped,
        "switched": {key: bool(exposure.get(key)) for key in sorted(set(SWITCHED.values()))}
        | {"forbid_machine_observations": bool(exposure.get("forbid_machine_observations"))},
        "expected": expected,
    }


# --------------------------------------------------------------------------- comparison


def raw_pairs(directory: Path) -> dict[str, tuple[dict, dict]]:
    """The raw envelopes of each mode, left and right, by the mode's name."""
    found: dict[str, dict[str, dict]] = {}
    for path in sorted((directory / "raw").glob("*.stdout.json")):
        stem = path.name.removesuffix(".stdout.json")
        _, rest = stem.split("-", 1)
        mode, side = rest.rsplit("-", 1)
        try:
            envelope = json.loads(path.read_text("utf-8"))
        except ValueError:
            envelope = {}
        found.setdefault(mode, {})[side] = envelope
    return {mode: (sides.get("left", {}), sides.get("right", {})) for mode, sides in found.items()}


def new_findings(envelope: dict) -> list[list[str]]:
    exposure = (envelope.get("data") or {}).get("exposure") or {}
    return [
        [item.get("path"), item.get("kind"), item.get("detail")] for item in exposure.get("new", [])
    ]


def messages(envelope: dict) -> list[str]:
    return [item.get("message", "") for item in envelope.get("errors", [])]


def compare_order(left: dict, right: dict) -> list[str]:
    problems = []
    for name, extract in (("data.exposure.new", new_findings), ("errors", messages)):
        ours, theirs = extract(left), extract(right)
        if ours == theirs:
            continue
        if sorted(map(json.dumps, ours)) == sorted(map(json.dumps, theirs)):
            first = next(i for i, (a, b) in enumerate(zip(ours, theirs, strict=False)) if a != b)
            problems.append(
                f"{name}: same items, order differs from #{first}: {ours[first]} / {theirs[first]}"
            )
        else:
            only_left = [item for item in ours if item not in theirs]
            only_right = [item for item in theirs if item not in ours]
            problems.append(f"{name}: only left {only_left[:8]}; only right {only_right[:8]}")
    return problems


def missing_seeds(envelope: dict, expected: dict[str, list[str] | None]) -> list[str]:
    reported: dict[str, set[str]] = {}
    for path, kind, _ in new_findings(envelope):
        reported.setdefault(path, set()).add(kind)
    problems = []
    for path, kinds in expected.items():
        if kinds is None:
            continue
        got = reported.get(path, set())
        if set(kinds) - got or (not kinds and got):
            problems.append(f"{path}: expected {kinds}, left reports {sorted(got)}")
    return problems


def is_refusal(envelope: dict) -> bool:
    return any(item.get("code") == "not_implemented" for item in envelope.get("errors", []))


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--left", required=True, type=Path, help="the reference relkit")
    parser.add_argument("--right", required=True, type=Path, help="the relkit compared")
    parser.add_argument("--parity", required=True, type=Path, help="relkit-parity")
    parser.add_argument("--work", required=True, type=Path, help="a new scratch directory")
    parser.add_argument("--cache", type=Path, help="RELKIT_CACHE_DIR with the pinned engines")
    parser.add_argument("repositories", nargs="+", type=Path)
    arguments = parser.parse_args(argv)
    work = arguments.work.resolve()
    private = write_policy(work)
    copies = []
    records: dict[str, dict[str, object]] = {}
    for index, source in enumerate(arguments.repositories):
        source = source.resolve()
        copy = work / "repos" / f"{index + 1}-{re.sub(r'[^A-Za-z0-9._-]', '-', source.name)}"
        records[copy.name] = prepare(source, copy, private)
        copies.append(copy)
    environment = dict(os.environ)
    environment.pop("RELKIT_PRIVATE_ROOT", None)
    if arguments.cache:
        environment["RELKIT_CACHE_DIR"] = str(arguments.cache.resolve())
    out = work / "parity"
    completed = subprocess.run(
        [
            str(arguments.parity),
            "--left",
            str(arguments.left),
            "--right",
            str(arguments.right),
            "--out",
            str(out),
            "--modes",
            "tree",
            "--no-download",
            *map(str, copies),
        ],
        env=environment,
        check=False,
    )
    failing = 0
    for index, copy in enumerate(copies):
        record = records[copy.name]
        directory = out / f"{index + 1}-{copy.name}"
        runs = [
            json.loads(line)
            for line in (directory / "runs.jsonl").read_text("utf-8").splitlines()
            if line
        ]
        pairs = raw_pairs(directory)
        verdicts = {}
        for run in runs:
            mode = run["mode"]
            left, right = pairs.get(mode, ({}, {}))
            problems = list(run["differences"]) + list(run["problems"])
            if mode == "tree" and is_refusal(right):
                verdicts[mode] = {"not_carried": "the right side refuses --owner"}
                continue
            problems += compare_order(left, right)
            problems += [f"seed: {line}" for line in missing_seeds(left, record["expected"])]
            verdicts[mode] = {
                "left_exit": run["left"]["outcome"]["exit"] if run["left"]["outcome"] else None,
                "right_exit": run["right"]["outcome"]["exit"] if run["right"]["outcome"] else None,
                "findings": len(new_findings(left)),
                "problems": problems,
            }
            failing += bool(problems)
        record["verdicts"] = verdicts
        print(f"{copy.name}: {json.dumps(verdicts, ensure_ascii=False)}")
    (work / "seeded-summary.json").write_bytes(
        (json.dumps(records, indent=2, ensure_ascii=False) + "\n").encode("utf-8")
    )
    if completed.returncode == 2:
        return 2
    return 1 if failing else 0


if __name__ == "__main__":
    raise SystemExit(main())
