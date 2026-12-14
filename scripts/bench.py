"""Offline POSIX benchmarks. Run with python3 scripts/bench.py PATH_TO_BINARY."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import statistics
import struct
import subprocess
import sys
import tempfile
import time
import uuid
import zlib


def png():
    def chunk(name, data):
        return struct.pack(">I", len(data)) + name + data + struct.pack(">I", zlib.crc32(name + data))

    w, h = 4096, 2304
    header = struct.pack(">2I5B", w, h, 8, 2, 0, 0, 0)
    pixels = (b"\x00" + bytes(range(256)) * (w * 3 // 256)) * h
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(pixels, 0)) + chunk(b"IEND", b""))


def run(binary, home, repeats):
    root = home / ".local/share/gflow-rs"
    root.mkdir(parents=True, mode=0o700)
    (root / "daemon.lock").mkdir()
    env = dict(PATH=os.environ["PATH"], HOME=str(home), GFLOW_RS_CHROME="/nonexistent")
    metrics = {}
    version = json.loads(subprocess.check_output([binary, "--version"], env=env))["version"]

    def bench(label, command, payload=None):
        samples = []
        with tempfile.TemporaryFile() as inp, tempfile.TemporaryFile() as out:
            if payload:
                inp.write(json.dumps(payload).encode())
            for _ in range(repeats + 1):
                if label == "publish_4k":
                    (home / "copy.png").unlink(missing_ok=True)
                inp.seek(0)
                out.seek(0)
                out.truncate()
                start = time.perf_counter()
                with subprocess.Popen([binary, *command.split()], env=env, cwd=home,
                                      stdin=inp, stdout=out) as child:
                    _, status, usage = os.wait4(child.pid, 0)
                    child.returncode = os.waitstatus_to_exitcode(status)
                wall = time.perf_counter() - start
                out.seek(0)
                raw = out.read()
                result = json.loads(raw)
                if child.returncode and not (label == "reserve_500" and result.get("state") == "blocked"):
                    raise RuntimeError((label, result))
                samples.append((wall * 1000, (usage.ru_utime + usage.ru_stime) * 1000,
                                usage.ru_maxrss / (1024 if sys.platform == "darwin" else 1) / 1024,
                                len(raw)))
        metrics[label] = dict(zip(("ms", "cpu_ms", "rss_mib", "stdout_bytes"),
                                  [round(statistics.median(col), 3) for col in zip(*samples[1:])]))
        return result

    job, media, project, batch, next_id = [str(uuid.uuid4()) for _ in range(5)]
    folder = root / job
    folder.mkdir()
    source = folder / (media + ".png")
    source.write_bytes(png())
    record = dict(id=job, project=project, mode="image", aspect="16:9", count=1,
                  items=[dict(media_id=media)])
    (folder / "media.json").write_text(json.dumps(record))
    (folder / "status.json").write_text(json.dumps(dict(id=job, state="delivery_failed",
                                                        project=project, submitted=True)))
    bench("plan", "plan image", dict(prompt="coast", project=project))
    result = bench("publish_4k", "recover", dict(id=job, out="copy.png"))
    if version != "0.5.5":
        bench("recover_4k", "recover", dict(id=job, out="copy.png"))
    assert hashlib.sha256((home / "copy.png").read_bytes()).digest() == hashlib.sha256(source.read_bytes()).digest()
    assert result["state"] == "complete"
    bench("status", "status " + job)
    if version != "0.5.5":
        queue = root / "batches" / batch
        queue.mkdir(parents=True)
        rows = [dict(id=i, mode="image", max_credits=0) for i in [job, next_id]]
        (queue / "queue.json").write_text(json.dumps(dict(id=batch, jobs=rows,
            fingerprint="bench", max_credits=0, reserved_credits=0)))
        (queue / "checkpoint.json").write_text('[0,"delivery_failed",[]]')
        for key in [job + ".claim", next_id + ".queued"]:
            (queue.parent / key).write_bytes(uuid.UUID(batch).bytes)
        assert bench("next_progress", "status --progress " + next_id)["id"] == next_id
        assert bench("batch_verified", "batch status " + batch)["completed"] == 1
        assets = [media] + [str(uuid.uuid4()) for _ in range(3)]
        for asset in assets[1:]:
            os.link(source, folder / (asset + ".png"))
        record.update(count=4, items=[dict(media_id=asset) for asset in assets])
        (folder / "media.json").write_text(json.dumps(record))
        files = [dict(result["files"][0], media_id=asset, path=str(folder / (asset + ".png")))
                 for asset in assets]
        (folder / "delivery/status.json").unlink()
        (folder / "status.json").write_text(json.dumps(dict(id=job, state="complete",
                                                        project=project, submitted=True, files=files)))
        (queue / "checkpoint.json").write_text('[0,"submitting",[]]')
        assert bench("batch_verified_x4", "batch status " + batch)["completed"] == 1
        assert bench("next_progress_x4", "status --progress " + next_id)["id"] == next_id
        reserve = dict(jobs=[dict(mode="image", prompt="mountains", project=project)] * 500)
        assert bench("reserve_500", "batch run", reserve)["state"] == "blocked"
        entries = [p.stat() for p in queue.parent.glob("*.queued") if p.stem != next_id]
        inodes = {s.st_ino: s.st_blocks * 512 for s in entries}
        metrics["reserve_500"]["index_bytes"] = sum(inodes.values()) // (repeats + 1)
        metrics["reserve_500"]["index_inodes"] = len(inodes) // (repeats + 1)
    return dict(version=version, repeats=repeats, results=metrics)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--repeats", type=int, default=7)
    parser.add_argument("--guard", action="store_true", help="check for large workload regressions")
    args = parser.parse_args()
    if args.repeats < 1:
        parser.error("--repeats must be positive")
    with tempfile.TemporaryDirectory() as temp:
        report = run(args.binary.resolve(), Path(temp), args.repeats)
    print(json.dumps(report, indent=2))
    if args.guard:
        rows = report["results"]
        if rows["reserve_500"]["index_inodes"] != 1:
            sys.exit("row ownership storage grew")
        if rows["next_progress_x4"]["cpu_ms"] >= rows["batch_verified_x4"]["cpu_ms"] / 2:
            sys.exit("progress polling too expensive relative to full verification")
        if rows["recover_4k"]["rss_mib"] > rows["plan"]["rss_mib"] + 16:
            sys.exit("repeat recovery appears to allocate a full image")
