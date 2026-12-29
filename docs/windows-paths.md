# Paths on Windows

Windows is not supported yet. This note records how Rhumbly treats Windows path forms.

`std::fs::canonicalize` returns verbatim paths such as `\\?\C:\work`. Rhumbly keeps that form
internally, including the root stored in the index and the registry, and converts it only at
the edges (`rhumbly_core::paths`):

| Edge | Rule |
|---|---|
| Output and error messages | `C:\...`, only if Windows reads both forms as the same file |
| Working directory, environment and path arguments of child processes | Same rule |
| Language-server URIs | `file:///C:/...` for any drive path, whatever its length |

A path keeps the `\\?\` prefix when the plain form is longer than 258 UTF-16 units, or has a
reserved device name or a component that ends in a dot or space. Network paths
(`\\?\UNC\...`) are never changed.

Limits:

- Live language servers do not work in a workspace on a network share. Rhumbly reports an
  invalid URI instead of sending one that the server cannot read.
- A server URI with a second `:` after the drive (an alternate data stream) is rejected.
- Linux and macOS paths are unchanged.
- `rhumbly eval truth build` is Unix-only, and its child processes are not converted.
