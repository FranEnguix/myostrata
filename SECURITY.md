# Security policy

## Supported versions

Security fixes are made on the latest released version. Before `1.0.0`, only the
most recent `0.y.z` release receives fixes.

## Reporting a vulnerability

Please report vulnerabilities privately through
[GitHub private vulnerability reporting](https://github.com/FranEnguix/myostrata/security/advisories/new).
Do not open a public issue for a suspected vulnerability.

Include, where possible:

- the Myostrata version and operating system,
- the Git version (`git --version`),
- the steps or a minimal repository that reproduces the problem,
- what you expected and what happened.

Do not include real credentials, private source code or personal data in a report.
You will receive an acknowledgement when the report has been reviewed. Fixes are
released as soon as practical and credited to the reporter if they wish.

## Security model in brief

Myostrata reads Git repositories that may contain untrusted content. Its design
goals are:

- **Passive analysis never executes repository code.** Myostrata does not run build
  scripts, package managers, language servers, Git hooks, filters, `textconv`,
  `fsmonitor` integrations or credential helpers declared by the analyzed
  repository while reading or analyzing it.
- **No network access unless you ask for it.** Network use is limited to an explicit
  fetch, an explicit sign-in, user-opened links and optional update checks, which
  are off by default.
- **Mutations are explicit.** Switching branches and creating temporary worktrees
  require confirmation, refuse unsafe states and never use force options.
- **Secrets stay in secure storage.** Personal access tokens are stored only in the
  operating system's secure credential store (or kept for the session only) and are
  never written to logs, caches, diagnostics or process arguments.

Myostrata is not a sandbox. External editors or tools that you choose to open
from Myostrata run with your own permissions and may execute project code.
