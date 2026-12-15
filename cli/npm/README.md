# OctoFHIR CLI

Run the native CLI from the GitHub release with Node.js 20 or later and npm.

```sh
npx --yes --package=https://github.com/octofhir/fhir-toolbox/releases/download/cli-v0.1.1/octofhir-cli-0.1.1.tgz octofhir doctor
```

Once the same package is published to npm, the equivalent command is
`npx --yes --package=@octofhir/cli@0.1.1 octofhir doctor`.

The first run downloads the release archive for your platform from GitHub.
The launcher checks its SHA-256, extracts the executable using system
`tar`, and checks the executable's SHA-256 before caching it under
`~/.cache/octofhir`. Both checksums are pinned in this package. A cached
binary is verified again on every run. Use `octofhir --offline` with a
populated cache to prohibit a download. Use `npx --offline` as well to
keep npm itself offline once the launcher is cached. The launcher also forwards npm offline mode to the native CLI.

Supported platforms are macOS (Intel and Apple Silicon), Linux with glibc
(x64 and arm64), and Windows x64 with the built-in tar.exe. No Rust toolchain
or npm install scripts are required.
