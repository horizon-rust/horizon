# Windows Code Signing (SignPath Foundation)

Windows 11 Smart App Control (SAC) and Microsoft Defender SmartScreen block unsigned Windows executables (`horizon-launcher-setup.exe`, `horizon-launcher.exe`, etc., see issue #10354).

To sign Windows launcher releases without storing private keys in the repository or paying for a commercial certificate, `.github/workflows/launcher.yml` includes an opt-in **SignPath Foundation** integration that runs only on real `main` releases inside the protected `release` environment (after `build`, before `SHA256SUMS` and `minisign` signing).

## Maintainer Setup

1. Enroll the `horizon-rust` organization and `horizon-launcher` project with [SignPath Foundation](https://signpath.org/) (free for open-source projects).
2. In SignPath, configure an artifact configuration covering `horizon-launcher-windows-*.zip` and `horizon-launcher-setup*.exe`, and a signing policy (default slug: `release-signing`).
3. In GitHub repository settings:
   - **Variables:**
     - `SIGNPATH_ORGANIZATION_ID`: SignPath organization ID (leaving this unset disables Windows Authenticode signing cleanly; branch builds and dry runs never run SignPath).
     - `SIGNPATH_PROJECT_SLUG` *(optional)*: defaults to `horizon-launcher`.
     - `SIGNPATH_SIGNING_POLICY_SLUG` *(optional)*: defaults to `release-signing`.
   - **`release` environment secret:**
     - `SIGNPATH_API_TOKEN`: SignPath CI pipeline connector API token.

## Local Verification

On Windows (with the Windows SDK `signtool.exe`):

```powershell
signtool verify /pa /v horizon-launcher-setup.exe
```
