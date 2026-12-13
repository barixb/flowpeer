"""Headless BurstPeer CLI interoperability and rate evidence on isolated profiles.

Uses a Python protocol implementation independent of librqbit. All payload is
synthetic, all sockets loopback, all application processes CREATE_NO_WINDOW.
"""
import argparse
import hashlib
import json
from pathlib import Path
import queue
import secrets
import shutil
import socket
import subprocess
import sys
import threading
import time
import urllib.request

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "research/backend-qualification/scripts"))
from wire_peer import FIXTURES, META, PIECE, SeedPeer, download
from run_wire_qualification import process, PROCESSES


def cli(binary, profile, *arguments):
    result = subprocess.run([str(binary), "--profile", str(profile), "--isolated", *map(str, arguments)],
                            capture_output=True, text=True, encoding="utf-8", timeout=60,
                            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    with (profile.parent / "commands.log").open("a", encoding="utf-8") as log:
        log.write(json.dumps({"profile": str(profile), "arguments": arguments, "returncode": result.returncode,
                              "stdout": result.stdout, "stderr": result.stderr}, default=str) + "\n")
    if result.returncode:
        raise RuntimeError(f"CLI {' '.join(map(str, arguments))}: {result.stderr}")
    return result.stdout.strip()


def setup(binary, profile, peer=None, download_bps=None, upload_bps=None):
    cli(binary, profile, "add", FIXTURES / "v1.torrent")
    snapshot = json.loads(cli(binary, profile, "list"))
    torrent_id = snapshot["torrents"][0]["id"]
    if peer:
        cli(binary, profile, "add-peer", torrent_id, peer)
    for direction, bps in [("download", download_bps), ("upload", upload_bps)]:
        if bps is not None:
            cli(binary, profile, "set", f"transfer.{direction}_bps", bps)
            cli(binary, profile, "set", f"transfer.{direction}_mode", "limited")
    cli(binary, profile, "start", torrent_id)
    return torrent_id


def run_frames(binary, profile, seconds, output):
    handle, lines, collector = process(binary,
        ["--profile", profile, "--isolated", "run", seconds], output)
    frames = []
    deadline = time.monotonic() + seconds + 45
    while handle.poll() is None or not lines.empty():
        if time.monotonic() > deadline:
            raise TimeoutError("CLI run did not stop")
        try:
            frame = lines.get(timeout=0.25)
        except queue.Empty:
            continue
        if "torrents" in frame:
            frames.append({"observed_at": time.monotonic(), "snapshot": frame})
    collector.join(timeout=2)
    assert handle.returncode == 0, f"CLI run failed {handle.returncode}; see {output}"
    assert frames, "missing run snapshots"
    return frames


def verify_partial(path):
    payload = path.read_bytes()
    valid = sum(PIECE for index in range(META["piece_count"])
                if hashlib.sha1(payload[index * PIECE:(index + 1) * PIECE]).hexdigest() == META["piece_sha1"][index])
    return valid


def interop(binary, run, report):
    peer = SeedPeer()
    seed_process = None
    try:
        profile = run / "download-profile"
        endpoint = f"{peer.endpoint[0]}:{peer.endpoint[1]}"
        torrent_id = setup(binary, profile, endpoint, download_bps=65536)
        first = run_frames(binary, profile, 6, run / "partial.log")
        cli(binary, profile, "stop", torrent_id)
        stopped_file = profile / "downloads/payload.bin"
        partial_bytes = verify_partial(stopped_file)
        assert 0 < partial_bytes < META["bytes"], f"not a partial download: {partial_bytes}"
        checkpoint_digest = hashlib.sha256(stopped_file.read_bytes()).hexdigest()
        stopped = run_frames(binary, profile, 2, run / "stopped.log")
        assert hashlib.sha256(stopped_file.read_bytes()).hexdigest() == checkpoint_digest, "payload changed while stopped"
        assert all(frame["snapshot"]["torrents"][0]["lifecycle"] == "Stopped" for frame in stopped), "stopped intent lost"
        cli(binary, profile, "set", "transfer.download_mode", "unlimited")
        cli(binary, profile, "start", torrent_id)
        resumed = run_frames(binary, profile, 12, run / "resumed.log")
        cli(binary, profile, "stop", torrent_id)
        digest = hashlib.sha256(stopped_file.read_bytes()).hexdigest()
        assert digest == META["payload_sha256"], "final download digest mismatch"
        assert any(frame["snapshot"]["torrents"][0]["verified_bytes"] == META["bytes"] for frame in resumed), "completion not reported"
        assert not peer.errors, peer.errors
        report["tests"].append({"name": "Product V1 download from Python; stop and OS process restart", "status": "PASS",
                                "partial_independently_validated_bytes": partial_bytes,
                                "partial_last_snapshot": first[-1]["snapshot"]["torrents"][0],
                                "resumed_last_snapshot": resumed[-1]["snapshot"]["torrents"][0],
                                "final_sha256": digest, "independent_seed_payload_bytes": peer.sent_payload,
                                "recovery": "full recheck of existing partial data; clean process restart; no power-loss claim"})
        seed_profile = run / "seed-profile"
        (seed_profile / "downloads").mkdir(parents=True)
        shutil.copyfile(FIXTURES / "payload.bin", seed_profile / "downloads/payload.bin")
        setup(binary, seed_profile)
        seed_process, lines, collector = process(binary,
            ["--profile", seed_profile, "--isolated", "run", 90], run / "seed.log")
        deadline = time.monotonic() + 40
        ready = None
        while time.monotonic() < deadline:
            snapshot = lines.get(timeout=5)
            if snapshot.get("torrents") and snapshot["torrents"][0]["verified_bytes"] == META["bytes"]:
                ready = snapshot
                break
        assert ready and ready["listen_addr"], "seed listener unavailable"
        result = download(ready["listen_addr"], run / "python-downloaded.bin")
        report["tests"].append({"name": "Product V1 upload to independent Python peer", "status": "PASS", **result})
    finally:
        peer.close()
        if seed_process is not None and seed_process.poll() is None:
            seed_process.terminate()
            seed_process.wait(timeout=10)


def api_call(endpoint, token, target, key=None, value=None):
    body = None if key is None else f"{key}\t{value}".encode()
    request = urllib.request.Request(f"http://{endpoint}{target}", data=body,
                                     headers={"Authorization": f"Bearer {token}"})
    # Explicitly ignore system HTTP proxy settings for loopback fixtures.
    with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(request, timeout=10) as response:
        return json.load(response)


def upload_rates(binary, run, report):
    profile = run / "upload-rate-profile"
    (profile / "downloads").mkdir(parents=True)
    shutil.copyfile(FIXTURES / "payload.bin", profile / "downloads/payload.bin")
    setup(binary, profile, upload_bps=32768)
    token = secrets.token_hex(32)
    token_file = run / "fixture-api-token.txt"
    token_file.write_text(token, encoding="ascii")
    with socket.socket() as reserve:
        reserve.bind(("127.0.0.1", 0))
        endpoint = f"127.0.0.1:{reserve.getsockname()[1]}"
    server, _, collector = process(binary,
        ["--profile", profile, "--isolated", "serve", endpoint, token_file], run / "upload-rate-server.log")
    try:
        deadline = time.monotonic() + 40
        while True:
            try:
                ready = api_call(endpoint, token, "/api/v1/session")
                if ready["torrents"][0]["verified_bytes"] == META["bytes"]:
                    break
            except OSError:
                pass
            if time.monotonic() > deadline:
                raise TimeoutError("rate server readiness")
            time.sleep(0.25)
        result = {}
        failure = []
        def receive():
            try:
                result.update(download(ready["listen_addr"], run / "rate-downloaded.bin", duration=200))
            except Exception as error:
                failure.append(str(error))
        receiver = threading.Thread(target=receive, daemon=True)
        receiver.start()
        windows = []
        for bps in [32768, 65536, 98304]:
            api_call(endpoint, token, "/api/v1/settings", "transfer.upload_bps", bps)
            time.sleep(3)  # let the previous budget and in-flight pipeline settle
            first = api_call(endpoint, token, "/api/v1/session")["torrents"][0]["uploaded_bytes"]
            started = time.monotonic()
            samples = []
            for _ in range(60):
                time.sleep(1)
                row = api_call(endpoint, token, "/api/v1/session")["torrents"][0]
                samples.append({"elapsed_s": time.monotonic() - started, "uploaded_bytes": row["uploaded_bytes"]})
            elapsed = time.monotonic() - started
            payload = samples[-1]["uploaded_bytes"] - first
            budget = bps * (elapsed + 1) + 16 * 16384
            # A ceiling pass also needs enough demand to establish saturation.
            status = "PASS" if bps * elapsed * 0.75 <= payload <= budget * 1.05 else "FAIL"
            windows.append({"limit_bps": bps, "elapsed_s": elapsed, "payload_bytes": payload,
                            "budget_including_one_second_burst_and_pipeline": budget, "status": status, "samples": samples})
        receiver.join(timeout=20)
        assert not receiver.is_alive(), "independent peer did not stop"
        assert not failure, failure
        report["tests"].append({"name": "Product upload limits and live 32768→65536→98304 transitions; three 60s windows",
                                "status": "PASS" if all(window["status"] == "PASS" for window in windows) else "FAIL",
                                "windows": windows, "independent_peer": result})
    finally:
        if server.poll() is None:
            server.terminate()
            server.wait(timeout=10)
        collector.join(timeout=2)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("run", type=Path)
    parser.add_argument("--upload-rates", action="store_true")
    args = parser.parse_args()
    args.run.mkdir(parents=True, exist_ok=False)
    report = {"product_binary": str(args.binary), "binary_sha256": hashlib.sha256(args.binary.read_bytes()).hexdigest(),
              "fixture_sha256": META["payload_sha256"], "tests": []}
    try:
        interop(args.binary, args.run, report)
        if args.upload_rates:
            upload_rates(args.binary, args.run, report)
    except Exception as error:
        report["tests"].append({"name": "product wire qualification", "status": "FAIL", "error": f"{type(error).__name__}: {error}"})
    finally:
        for handle in PROCESSES:
            if handle.poll() is None:
                handle.terminate()
                handle.wait(timeout=10)
        (args.run / "report.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"report": str(args.run / "report.json"), "tests": [{"name": item["name"], "status": item["status"], "error": item.get("error")} for item in report["tests"]]}, indent=2))
    return 0 if all(test["status"] == "PASS" for test in report["tests"]) else 1


if __name__ == "__main__":
    raise SystemExit(main())
