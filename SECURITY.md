# Security reports

Do not report suspected credentials, private owner values, exploitable trust-boundary
failures or unredacted diagnostics in public issues or pull requests.

Send a private report to **el.muratovnik@gmail.com**, the maintainer address in this
project's package metadata. If GitHub's private vulnerability reporting is enabled
for this repository, that private channel is also suitable; do not assume it is
available or create a public issue when it is not.

Include the release-kit version (`relkit --version`), affected command/adapter,
platform, a synthetic reproducer and the expected versus observed behavior. State whether the issue
requires a malicious project, a compromised trusted publisher, local concurrent
writers or only ordinary user actions. Redact tokens, private values, local paths
and personal data. Do not send live credentials; a minimally redacted example is
usually sufficient to establish the issue.

A report is not permission to test against another user's project, publish a
release, change repository visibility or delete history. Coordinate any live
reproduction with the maintainer first. No response-time or support-lifetime SLA
is promised by this document.

Hash pinning, `sha256.sum` and a repository's pin detect changes relative to approved
inputs; they do not make initially malicious code safe. The installers check little:
`relkit-installer.sh` verifies the archive's digest only when `sha256sum` is
available, and `relkit-installer.ps1` verifies none, so both rely on TLS and the
immutable release. The [verified install path](docs/distribution.md#integrity-and-trust)
checks an archive's membership in the signed release and its build provenance with
`gh` before anything runs. Project commands are trusted code, not an
operating-system sandbox.

Before a previously private repository or artifact is made public, follow the
[publication review](docs/publication-review.md). A clean current tree does not
establish that historical releases, hosted logs or attachments are safe to disclose.
