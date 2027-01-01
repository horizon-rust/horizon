# Windows code signing (SignPath Foundation)

Windows 11 Smart App Control and Microsoft Defender SmartScreen block or warn about unsigned programs (#10354).
[SignPath Foundation](https://signpath.org/) signs open-source projects' Windows programs for free, and Horizon is one
of them. The private key stays with SignPath. Signed launcher releases are **off** until the repository variable
`SIGNPATH_RELEASES` is `1`; until then `launcher.yml` releases Windows with the other platforms, unsigned.

## Test signing

`.github/workflows/windows-signing.yml`, started by hand on `main`, publishes nothing:

1. `build` builds the x64 and ARM64 launchers as `launcher.yml` does.
2. `sign` sends both to SignPath in one request. It is the only job with SignPath's token, and runs no code from the
   repository.
3. `windows-package.yml` checks each file that comes back (signer, signature, version resource, architecture, `--version`) and
   puts the same file into the ZIP and the setup exe, which is the launcher under another name.

```sh
gh workflow run windows-signing.yml --ref main
```

The run's summary links the signing request. The files are the run's artifacts for three days. Their certificate is
self-signed, so Windows does not trust them: they are not for players.

## Signed releases

A person has to approve every signature, which can take hours. So with `SIGNPATH_RELEASES=1`, `launcher.yml` releases
Linux and macOS at once, without Windows files, and Windows gets releases of its own:

1. **Ask.** `windows-signing.yml` runs once a day (14:23 UTC). If a merged pull request changed the launcher since the
   last release with Windows files, it reserves the next version with a tag, builds main's newest commit, runs the tests
   and the smoke test, sends the files to SignPath and ends. As before, ARM64 is left out if it fails. For an urgent fix:

   ```sh
   gh workflow run windows-signing.yml --ref main -f release=true
   ```
2. **Approve** the request in SignPath. The run's summary links it.
3. **Publish.** `windows-release.yml` looks every 20 minutes, or at once with
   `gh workflow run windows-release.yml --ref main`. It fetches the signed files, checks them, signs `SHA256SUMS` with
   the release key and publishes `launcher@X.Y.Z`, all files at once. Windows launchers find it by themselves: they take
   the newest release with a file for their platform.

Only the newest request can become a release. A request that was denied, failed, was replaced by a newer one or waited
for three days loses its tag. Nothing of it was published, and its number stays unused or goes to the next release.

The setup exe and the exe in the ZIP are the signed file, byte for byte. `SHA256SUMS` is made after the signing and never
changed.

To go back, set `SIGNPATH_RELEASES` to anything else: the next launcher release has every platform again.

**Before turning it on**, these must know releases without a file for every platform:

- the mirror behind dl.playhorizon.dev, which every launcher reads. It has to keep the newest releases of each platform,
  and to take a Windows release whose number is below a newer Linux one;
- `horizon-rust/linux-packages`' `fetch.py`, which has to skip releases without the Linux archive;
- the website's download buttons (`horizon-rust/horizon-site`), which have to take each system's file from the newest
  release that has it;
- `min_launcher` in `launcher/links.json`: name a version Windows has too.

## What SignPath asks for

- Every job of the run, up to the signing request, runs on a GitHub-hosted runner. `launcher.yml` tests on Blacksmith's,
  so the signing has a workflow of its own.
- The unsigned file is an artifact of that run.
- Only Horizon's own programs are signed.
- A person approves each release (`release-signing`). `test-signing` needs no approval.

## Setup

| Where | What |
| --- | --- |
| SignPath project `horizon` | Signing policies `test-signing` (self-signed certificate) and `release-signing` (`main` only; its certificate isn't issued yet) |
| Artifact configuration `windows-launcher` | A ZIP with `x64/horizon-launcher.exe` and optionally `arm64/horizon-launcher.exe`. Each must have the product name `Horizon Launcher` and the product version given as the parameter `version` (`launcher/build.rs` sets both) |
| [SignPath's GitHub App](https://github.com/apps/signpath) | Installed on the organisation, for this repository only. SignPath refuses every request without it |
| GitHub environment `windows-signing` | Protected branches only; the secret `SIGNPATH_API_TOKEN`, of a SignPath user who may submit to both policies |
| Repository variable `SIGNPATH_RELEASES` | `1`: Windows is released on its own, signed |

## Checking a file

```powershell
Get-AuthenticodeSignature horizon-launcher-setup.exe | Format-List
signtool verify /pa /v horizon-launcher-setup.exe   # with the Windows SDK
```
