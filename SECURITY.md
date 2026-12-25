# Security Policy

<b>English</b> | <a href="./SECURITY.zh-CN.md">简体中文</a>

## Supported Versions

HyperZip ships as a portable Windows binary. Security fixes are provided for the latest released minor line.

| Version | Supported |
| :--- | :--- |
| 2.0.x (latest release) | Yes |
| Older releases / self-built binaries | No |

## Reporting a Vulnerability

**Do not open a public issue for a security problem.** Report it privately through GitHub's private vulnerability reporting:

1. Go to <https://github.com/ns2250225/hyperZip/security/advisories/new>.
2. Describe the issue, the affected component (GUI / `hzip` CLI / shell extension / a specific format parser), and the HyperZip version.
3. Attach a proof of concept if you have one — a minimal archive sample is usually enough for parser and extraction issues.

If you cannot use GitHub Security Advisories, open a public issue that contains **no exploit details** and ask the maintainers for a private channel.

### What to include

- HyperZip version (see the About dialog or `hzip --version`) and Windows build
- Exact reproduction steps, including `hzip` arguments or GUI actions
- The crafted archive / file when the issue is input-dependent
- Observed impact: crash, out-of-bounds access, path escape, memory growth, data exposure, etc.

## Scope

In scope:

- Archive extraction path handling: Zip Slip, absolute paths, drive prefixes, NTFS ADS, symlink escapes, Windows reserved device names
- Bomb / resource-exhaustion guards (`ZipBombGuard`, entry and size limits)
- Parser memory safety and panics in any supported format backend
- Filename spoofing defenses (RTLO / bidi override, double extensions)
- Password vault handling (DPAPI usage, in-memory wiping) and privacy-mode packing
- Windows Hello gating, Defender / AMSI integration, Mark of the Web propagation

Out of scope:

- Issues that require an already-compromised machine, administrator-level attackers, or physical access
- Unsupported Windows versions and non-`x86_64` builds
- Vulnerabilities in third-party crates that have no exploitable path inside HyperZip (report those upstream)
- Social engineering, denial of service against GitHub infrastructure, or missing hardening headers in unrelated tooling

## Disclosure

Please give the maintainers a reasonable window to ship a fix before publishing details. Accepted reports are credited in [CHANGELOG.md](./CHANGELOG.md) unless you prefer to stay anonymous.
