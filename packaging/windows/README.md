# Windows portable preview packaging

Preview 3 adds the per-user x64 Inno Setup installer in `BurstPeer.iss`.
Generate a validated stage with `stage_installer.py`; it rejects acceptance
reports for a different CLI and checks PE imports through the original packager.
Compile with official Inno Setup 7 x64, passing `/DStageDir=ABSOLUTE_STAGE`
and `/DOutputDirPath=ABSOLUTE_OUTPUT`. No global tool installation is required;
Inno Setup's own `/PORTABLE=1 /CURRENTUSER /DIR=...` mode is supported.

`verify_installer.py --setup SETUP --stage STAGE --output NEW_DIRECTORY` tests
the exact setup in `/PORTABLE=1` mode, installed payload digests, reinstall,
CLI and desktop help, and uninstall while retaining generated profile/download
sentinels. It writes no shell shortcuts/uninstall registry entry and therefore
does not qualify normal Windows shell integration. This mode is for controlled
testing; ordinary interactive installation creates the per-user Start shortcut
and uninstall registration. No file or magnet association is claimed.

The original, dependency-free `package_preview.py` reads PE headers and archive inputs. It never executes a binary or opens a desktop window. Do not package until the current build has passed its required checks.

Inspect inputs without producing an archive:

```powershell
python .\packaging\windows\package_preview.py --binary-dir .\target\v1-check\x86_64-pc-windows-gnullvm\debug --notices .\research\preview-notices --check-only
```

Once the current binaries and notices are confirmed, create the portable archive:

```powershell
python .\packaging\windows\package_preview.py --binary-dir .\target\v1-check\x86_64-pc-windows-gnullvm\debug --notices .\research\preview-notices
```

Default output is `deliverables/BurstPeer-v0.1.0-v1-preview-windows-x64.zip`. Use `--output PATH` for another new destination. Existing output is refused. Packaging is not a runtime qualification or legal audit.

Inputs are `BurstPeer.exe` and `burstpeer-cli.exe`. Both must have valid DOS/PE signatures, x64 machine headers and PE32+ optional headers. Both normal import descriptors and delay-import descriptors are traversed. Windows DLLs actually present in the host's `%SystemRoot%\System32` and virtual `api-ms-*`/`ext-ms-*` API sets are excluded. Any other import fails by default, even if an adjacent DLL happens to exist. After inspecting a required runtime DLL, explicitly allow its basename with `--runtime-dll NAME` and place that exact DLL beside the binaries. The same x64 PE validation and recursive dependency checks apply. The script never searches a compiler/toolchain tree for redistributables.

The archive contains:

- Desktop and CLI binaries, plus any explicitly approved adjacent runtime DLLs.
- An honest preview README covering the current V1 scope, pending independent wire qualification and remaining final-scope features.
- The acceptance wrapper and Python harness, original independent Python wire peer and the synthetic 8 MiB V1 fixture with metadata.
- Every regular file under the provided notices directory, if it exists. Symlinks are refused. Notice inclusion does not establish a completed legal audit or determine licensing for original application code.
- `manifest.json`: SHA-256 and length of every other payload file, plus actual PE imports and system-exclusion reasons. `SHA256SUMS` also covers the manifest; checksum indexes cannot include their own digest.

All archive entries use relative portable paths. Traversal, absolute paths, duplicate names including case collisions and malformed Windows paths are rejected. The script reopens the completed archive, checks the exact entry inventory, compares every payload digest and tests CRCs. A validation failure exits nonzero; only the final `PACKAGED_PREVIEW_NOT_RUNTIME_QUALIFIED` result indicates the archive validation passed. No source tree or existing user file is overwritten.

The acceptance wrapper automatically chooses a CLI beside the extracted package root, otherwise the checkout's standard integration build. `-Binary PATH` always overrides detection. No acceptance or GUI test runs automatically during packaging.
