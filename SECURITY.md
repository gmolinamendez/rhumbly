# Security Policy

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.

Instead, report vulnerabilities privately through GitHub's **Private Vulnerability Reporting** feature under the repository's **Security** tab (`Security` → `Advisories` → `Report a vulnerability`).

Include as much of the following as you can:

- A description of the issue and potential impact (for example: path traversal, symlink escape, secret leakage, denial of service, or command execution).
- Minimal steps or a fixture to reproduce it.
- The Rhumbly commit or version and your operating system.

We will acknowledge receipt, investigate, and coordinate disclosure once a fix is available.

## Scope

Rhumbly treats indexed source files, configuration files, documentation, and adapter outputs as untrusted data. Reports involving the following are in scope:

- Path traversal or symlink escapes outside the target repository root.
- Secret or token exposure in CLI output, MCP output, exports, daemon IPC, or local UI responses.
- Unbounded memory, disk, or CPU exhaustion on crafted inputs.
- Unauthorized execution via adapters, daemon IPC, or local UI endpoints.
