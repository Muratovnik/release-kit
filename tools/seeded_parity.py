"""Seed copies of real repositories with findings and compare two relkit audits of them.

Agreement of two implementations on clean trees says little about agreement on
findings. This copies each named repository, puts violations of every kind the tree
audit reports into the copy, and runs `relkit-parity` in tree mode on the copies:

    python tools/seeded_parity.py --left REFERENCE --right RELKIT --parity RELKIT_PARITY \\
        --work DIR [--cache DIR] REPOSITORY...

Each repository is only read: `git clone --no-hardlinks` copies it below `--work`. The
copy is then changed in its working tree and index, never committed:

- everything the copy tracks stays, archives, Git bundles, Git LFS pointers and
  submodules included, and so do the `[exposure]` keys of its `relkit.toml`;
- the seeds' declarations are added to `[exposure]`: an exclusion, a baseline entry for
  a seeded finding and a stale one, required ignores (one the copy ignores, one it does
  not), required and declared provenance, `forbid_png_metadata` and `hosted_ci`
  switched on, and a provider;
- the copy's local `releasekit.privateRoot` names a synthetic owner policy written
  below `--work`;
- the seeds are written and staged, one left unstaged as an untracked candidate, and
  a submodule entry is added to the index.

Every seed value is invented. The seeds of the attribution, planning and observation
rules are written into every copy; they are findings only where the copy's
`relkit.toml` switches the rule on, which is also what is compared.

`relkit-parity` compares the tree audit with `--owner` and, where the left side fails
it, the same audit without `--owner`. Besides what it compares, this compares the order
and the detail of `data.exposure.new`, the order of `data.exposure.excluded` and
`data.exposure.stale` and the order of the error messages, which `relkit-parity`
reduces to multisets or leaves out, and it checks in each run that the left side
reports every seed, so a seed that stopped firing is visible. The result is in
`--work/seeded-summary.json`; exit 0 when everything agrees, 1 when anything differs, 2
when the run could not be made.

The inputs below are spelled with the tokens of `tools/python_tables.py`, so this file
is not a finding of this repository's own audit.
"""

from __future__ import annotations

import argparse
import gzip
import io
import json
import os
import re
import subprocess
import sys
import tomllib
import zipfile
import zlib
from collections.abc import Callable, Sequence
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))

from releasekit.exposure import audit, hosted_ci, rules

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

EXCLUDED = f"{SEED}/excluded"
BASELINED = f"{SEED}/baselined"
DECLARED = f"{SEED}/provenance"
UNIGNORED = f"{SEED}-unignored"
IGNORED = f"{SEED}-ignored"
WORKFLOWS = ".github/workflows"
GITLINK = f"{SEED}/vendor/module"


def seeded_exposure() -> dict[str, object]:
    """What the seeds declare in `[exposure]`: lists are appended to the copy's, tables
    merged into its tables, and the switches set."""
    return {
        "exclude": [f"{EXCLUDED}/*"],
        "required_ignores": [UNIGNORED, IGNORED],
        "provenance_required": [f"{DECLARED}/*"],
        "baseline": {
            f"{BASELINED}/recorded.txt": [rules.HOME_DIRECTORY],
            f"{BASELINED}/stale.txt": [rules.HOME_DIRECTORY],
        },
        "provenance": {
            f"{DECLARED}/synthetic.json": "synthetic",
            f"{DECLARED}/derived.json": "machine-derived",
        },
        "forbid_png_metadata": True,
        "hosted_ci": hosted_ci.PUBLIC_ONLY,
    }


# What the left side must also report besides `data.exposure.new`: a baselined finding,
# a stale entry (a message that starts with its path) and the excluded paths.
EXPECTED_BASELINED = ([f"{BASELINED}/recorded.txt", rules.HOME_DIRECTORY],)
EXPECTED_STALE = (f"{BASELINED}/stale.txt",)
EXPECTED_EXCLUDED = (f"{EXCLUDED}/owner.md", f"{EXCLUDED}/builtin.md", f"{EXCLUDED}/model.bin")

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


def png(*chunks: tuple[bytes, bytes]) -> bytes:
    """A one-pixel PNG with `chunks` between its header and its image data."""

    def chunk(kind: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(kind + data).to_bytes(4, "big")
        return len(data).to_bytes(4, "big") + kind + data + crc

    header = (1).to_bytes(4, "big") * 2 + bytes((8, 0, 0, 0, 0))
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + b"".join(chunk(kind, data) for kind, data in chunks)
        + chunk(b"IDAT", zlib.compress(b"\x00\x00"))
        + chunk(b"IEND", b"")
    )


def archive(members: dict[str, bytes]) -> bytes:
    """A ZIP archive of `members`, the same bytes on every run."""
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w", zipfile.ZIP_DEFLATED) as written:
        for name, payload in members.items():
            written.writestr(zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0)), payload)
    return buffer.getvalue()


# A seed's expected kinds: the kinds the left side must report at its path (more may be
# reported), or, marked exact, all the kinds it may report there.
Seed = tuple[str, bytes | None, tuple[str, ...] | None, bool]


def seeds() -> list[Seed]:
    """Every seed: its path, its bytes, the kinds the left side must report there and
    whether those are all it may report.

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
    inner = archive({"notes/codename.txt": b"The codename is zentrovale.\n"})
    unguarded = "on: push\njobs:\n  seeded:\n    runs-on: ubuntu-latest\n"
    guarded = (
        "on: push\njobs:\n  seeded:\n"
        "    if: ${{ github.event.repository && !github.event.repository.private }}\n"
        "    runs-on: ubuntu-latest\n"
    )
    home = "cd %S%home%S%someone%S%seeded\n"
    lfs = "version https://git-lfs.github.com/spec/v1\noid sha256:" + "0" * 64 + "\nsize 42\n"
    exact: list[tuple[str, str | bytes | None, tuple[str, ...]]] = [
        # Archives: a private value in a member and in a member of a nested archive.
        (f"{SEED}/archive.zip", inner, (pv,)),
        (f"{SEED}/nested.zip", archive({"plain.txt": b"clean\n", "inner.zip": inner}), (pv,)),
        # An exclusion keeps the owner kinds and drops the builtin ones.
        (f"{EXCLUDED}/owner.md", "Ask Quillmoor Vantage.\n" + home, (pv,)),
        (f"{EXCLUDED}/builtin.md", home, ()),
        # A baselined finding, and an entry whose file no longer carries its kind.
        (f"{BASELINED}/recorded.txt", home, ()),
        (f"{BASELINED}/stale.txt", "clean\n", ()),
        # The required ignores are reported by their names, only where not ignored.
        (UNIGNORED, None, (rules.NOT_IGNORED,)),
        (IGNORED, None, ()),
        # PNG metadata.
        (
            f"{SEED}/images/text.png",
            png((b"tEXt", b"Comment\x00seeded note")),
            (audit.PNG_METADATA,),
        ),
        (f"{SEED}/images/plain.png", png(), ()),
        # Provenance: a gap, a declared synthetic file and a machine-derived one.
        (f"{DECLARED}/gap.json", "{}\n", (audit.PROVENANCE_MISSING,)),
        (f"{DECLARED}/synthetic.json", "{}\n", ()),
        (f"{DECLARED}/derived.json", "{}\n", (audit.MACHINE_DERIVED,)),
        # Hosted CI: an unguarded job and a guarded one.
        (f"{WORKFLOWS}/{SEED}.yml", unguarded, (hosted_ci.HOSTED_CI,)),
        (f"{WORKFLOWS}/{SEED}-guarded.yml", guarded, ()),
        # Content the audit does not open: a Git LFS pointer, also where it is excluded,
        # a Git bundle, a compressed archive and a submodule (written by `prepare`).
        (f"{SEED}/model.bin", lfs, (audit.EXTERNAL_CONTENT,)),
        (f"{EXCLUDED}/model.bin", lfs, (audit.EXTERNAL_CONTENT,)),
        (
            f"{SEED}/history.bundle",
            "# v2 git bundle\n",
            (audit.EXTERNAL_REPOSITORY, rules.FORBIDDEN_KIND),
        ),
        (f"{SEED}/data.tar.gz", gzip.compress(b"clean\n", mtime=0), (audit.EXTERNAL_CONTENT,)),
        (GITLINK, None, (audit.EXTERNAL_REPOSITORY,)),
    ]

    def encoded(body: str | bytes | None) -> bytes | None:
        return body if body is None or isinstance(body, bytes) else spell(body).encode("utf-8")

    return [(path, encoded(body), kinds, False) for path, body, kinds in entries] + [
        (path, encoded(body), kinds, True) for path, body, kinds in exact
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


HEADER = re.compile(r"^\[\[?\s*([A-Za-z0-9_.\"' -]+?)\s*\]\]?\s*(?:#.*)?$")


def toml_value(value: object) -> str:
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, str):
        return json.dumps(value, ensure_ascii=False)
    if isinstance(value, list):
        return "[" + ", ".join(toml_value(item) for item in value) + "]"
    raise SystemExit(f"relkit.toml: cannot write {value!r}")


def merged_exposure(original: dict[str, object]) -> dict[str, object]:
    """The copy's `[exposure]` with the seeds' declarations and the provider added."""
    exposure = dict(original)
    for key, value in seeded_exposure().items():
        if isinstance(value, list):
            exposure[key] = [*exposure.get(key, []), *value]
        elif isinstance(value, dict):
            exposure[key] = {**exposure.get(key, {}), **value}
        else:
            exposure[key] = value
    providers = dict(exposure.get("providers", {}))
    providers[PROVIDER] = {
        "role": "product-data-provider",
        "allowed_surfaces": list(PROVIDER_SURFACES),
    }
    exposure["providers"] = providers
    return exposure


def exposure_lines(exposure: dict[str, object]) -> list[str]:
    """`[exposure]` as TOML: its values, then a table for each table it holds."""
    lines = ["[exposure]"]
    lines += [
        f"{key} = {toml_value(value)}"
        for key, value in exposure.items()
        if not isinstance(value, dict)
    ]
    for key, value in exposure.items():
        if not isinstance(value, dict):
            continue
        if key == "providers":
            for name, table in value.items():
                lines.append(f"[exposure.providers.{json.dumps(name, ensure_ascii=False)}]")
                lines += [f"{field} = {toml_value(item)}" for field, item in table.items()]
            continue
        lines.append(f"[exposure.{key}]")
        lines += [
            f"{json.dumps(name, ensure_ascii=False)} = {toml_value(item)}"
            for name, item in value.items()
        ]
    return lines


def rewrite_config(copy: Path) -> dict[str, object]:
    """Add the seeds' declarations to the copy's relkit.toml; return its `[exposure]`."""
    path = copy / "relkit.toml"
    source = path.read_text("utf-8") if path.exists() else ""
    original = tomllib.loads(source)
    exposure = merged_exposure(original.get("exposure", {}))
    kept = []
    skipping = False
    for line in source.splitlines():
        header = HEADER.match(line)
        if header:
            name = header.group(1).strip().strip("\"'")
            skipping = name == "exposure" or name.startswith("exposure.")
        if not skipping:
            kept.append(line)
    written = "\n".join([*kept, "", *exposure_lines(exposure)]) + "\n"
    rewritten = tomllib.loads(written)
    for key in set(original) | set(rewritten):
        if key != "exposure" and original.get(key) != rewritten.get(key):
            raise SystemExit(f"{path}: rewriting [exposure] changed [{key}]")
    if rewritten.get("exposure") != exposure:
        raise SystemExit(f"{path}: the rewritten [exposure] is not the one intended")
    path.write_bytes(written.encode("utf-8"))
    return exposure


def ignore(copy: Path, surface: str) -> None:
    """Append an ignore rule for `surface` to the copy's root .gitignore."""
    path = copy / ".gitignore"
    present = path.read_bytes() if path.exists() else b""
    if present and not present.endswith(b"\n"):
        present += b"\n"
    path.write_bytes(present + f"/{surface}\n".encode())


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
    exposure = rewrite_config(copy)
    ignore(copy, IGNORED)
    git(copy, "config", "releasekit.privateRoot", str(private))
    expected: dict[str, list[str] | None] = {}
    exact: list[str] = []
    written: list[str] = []
    for relative, payload, kinds, complete in seeds():
        expected[relative] = expected_kinds(kinds, exposure)
        if complete:
            exact.append(relative)
        if payload is None:
            continue
        target = copy / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(payload)
        written.append(relative)
    # Forced: a copy's ignore rules must not keep a seed out of the inventory.
    git(copy, "add", "-f", "--", "relkit.toml", ".gitignore", *written)
    # A submodule entry pointing at a commit, its directory present as a checkout
    # leaves it.
    head = git(copy, "rev-parse", "HEAD").strip()
    git(copy, "update-index", "--add", "--cacheinfo", f"160000,{head},{GITLINK}")
    (copy / GITLINK).mkdir(parents=True)
    (copy / GITLINK / "README.md").write_bytes(b"submodule content\n")
    untracked, body = UNTRACKED
    (copy / untracked).write_bytes(spell(body).encode("utf-8"))
    expected[untracked] = [rules.DECLARED_NAME]
    return {
        "source": str(source),
        "source_head": git(source, "rev-parse", "HEAD").strip(),
        "switched": {key: bool(exposure.get(key)) for key in sorted(set(SWITCHED.values()))}
        | {"forbid_machine_observations": bool(exposure.get("forbid_machine_observations"))},
        "expected": expected,
        "exact": exact,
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


def exposure_list(name: str) -> Callable[[dict], list]:
    def extract(envelope: dict) -> list:
        return list(((envelope.get("data") or {}).get("exposure") or {}).get(name, []))

    return extract


def compare_order(left: dict, right: dict) -> list[str]:
    problems = []
    for name, extract in (
        ("data.exposure.new", new_findings),
        ("data.exposure.excluded", exposure_list("excluded")),
        ("data.exposure.stale", exposure_list("stale")),
        ("errors", messages),
    ):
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


def missing_seeds(envelope: dict, record: dict[str, object]) -> list[str]:
    """What the left side's envelope lacks of the seeds, or reports beyond an exact one."""
    reported: dict[str, set[str]] = {}
    for path, kind, _ in new_findings(envelope):
        reported.setdefault(path, set()).add(kind)
    exact = set(record["exact"])
    problems = []
    for path, kinds in record["expected"].items():
        if kinds is None:
            continue
        got = reported.get(path, set())
        if set(kinds) - got or ((path in exact or not kinds) and got - set(kinds)):
            problems.append(f"{path}: expected {kinds}, left reports {sorted(got)}")
    baselined = [
        [item.get("path"), item.get("kind")] for item in exposure_list("baselined")(envelope)
    ]
    problems += [
        f"baselined: {item} is missing" for item in EXPECTED_BASELINED if item not in baselined
    ]
    stale = exposure_list("stale")(envelope)
    problems += [
        f"stale: no entry for {path}"
        for path in EXPECTED_STALE
        if not any(entry.startswith(f"{path}:") for entry in stale)
    ]
    excluded = exposure_list("excluded")(envelope)
    problems += [
        f"excluded: {path} is missing" for path in EXPECTED_EXCLUDED if path not in excluded
    ]
    return problems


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
            problems += compare_order(left, right)
            problems += [f"seed: {line}" for line in missing_seeds(left, record)]
            verdicts[mode] = {
                "left_exit": run["left"]["outcome"]["exit"] if run["left"]["outcome"] else None,
                "right_exit": run["right"]["outcome"]["exit"] if run["right"]["outcome"] else None,
                "findings": len(new_findings(left)),
                "problems": problems,
            }
            failing += bool(problems)
        # The seeds fail the owner audit, so both pairs run: with `--owner` and without.
        absent = sorted({"tree", "tree-no-owner"} - set(verdicts))
        if absent:
            verdicts["absent"] = {"problems": [f"no {mode} run" for mode in absent]}
            failing += 1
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
