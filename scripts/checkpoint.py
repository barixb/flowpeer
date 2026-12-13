"""Save original project sources and reproducible test fixtures, excluding build/cache state."""
from pathlib import Path
import hashlib
import json
import zipfile

root = Path(__file__).resolve().parents[1]
output = root / "deliverables" / "BurstPeer_Development_Checkpoint_2026-12-06.zip"
paths = set()
for name in ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "README.md"):
    paths.add(root / name)
for name in ("crates", "docs", "scripts", "tests", "deliverables/BurstPeer_v0.1", "research/backend-qualification/fixtures"):
    for path in (root / name).rglob("*"):
        relative = path.relative_to(root)
        if not path.is_file() or any(part.startswith("target") or part in {"__pycache__", ".git"} for part in relative.parts):
            continue
        if path.suffix in {".exe", ".rlib", ".pdb", ".pyc"}:
            continue
        if path.name == "Cargo.lock" and relative.parts[0] == "crates":
            continue
        paths.add(path)
for name in ("A00_REPORT.md", "README.md", "CAPABILITIES.md", "RESOURCES.md", "PROTOCOL_ROADMAP.md", "DEPENDENCIES_LICENSES.md", "BENCHMARK_PLAN.md", "test-results.csv", "capabilities.csv"):
    path = root / "research" / "backend-qualification" / name
    if path.is_file():
        paths.add(path)
records = []
with zipfile.ZipFile(output, "w", zipfile.ZIP_DEFLATED, compresslevel=6) as archive:
    for path in sorted(paths):
        data = path.read_bytes()
        name = path.relative_to(root).as_posix()
        archive.writestr(name, data)
        records.append({"path": name, "bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()})
    manifest = {"kind": "development-checkpoint-not-a-release", "application_version": "0.1.0-development", "transfer_backend": "BLOCKED", "native_desktop_runtime": "FAILED_TO_START_TEST_HARNESS", "core_tests_passed": 135, "desktop_model_tests_passed": 7, "files": records, "excluded": "Build outputs, caches, personal profiles, third-party source snapshots and runtime executables; see existing A00 qualification delivery for original upstream evidence."}
    archive.writestr("CHECKPOINT_MANIFEST.json", json.dumps(manifest, indent=2, ensure_ascii=False))
with zipfile.ZipFile(output) as archive:
    assert archive.testzip() is None
    assert len(archive.namelist()) == len(set(archive.namelist()))
    for record in records:
        assert hashlib.sha256(archive.read(record["path"])).hexdigest() == record["sha256"]
print(json.dumps({"path": str(output), "files": len(records) + 1, "bytes": output.stat().st_size, "sha256": hashlib.sha256(output.read_bytes()).hexdigest()}))
