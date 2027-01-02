#!/usr/bin/env python3
"""Replay a recorded level comparison, or rescore its recorded passes."""

import argparse
import json
import os
import platform
import shutil
import statistics
import subprocess
import tempfile
import zlib
from pathlib import Path

from bench import CORPUS, ROOT, cpu, download, sha

FLATE2 = "3ba1d3d360334104c4066dd228df3d2e052bfaa3"
PARENT = "5ee4f4c533cc22071f7e4284400adf6083c43dd3"
ADAPTER = "3279ec599451744f4662954b7983af0ae7a51f9e"


def prepare(work, recording):
    race = work / "race"
    shutil.copytree(ROOT / "race", race, ignore=shutil.ignore_patterns("target"))
    if "lockfile" in recording:
        (race / recording["lockfile"]).replace(race / "Cargo.lock")
    if "patch" in recording:
        subprocess.run(["git", "apply", "-p3", str(ROOT / recording["patch"])], cwd=race, check=True)
    for key, path in (("harness", "src/main.rs"), ("lock", "Cargo.lock")):
        if sha((race / path).read_bytes()) != recording[key]:
            raise SystemExit(f"race/{path} differs from the recording")
    files = [f for f in json.loads((ROOT / "files.json").read_text()) if f["path"].startswith("silesia/")]
    if {f["path"]: f["sha256"] for f in files} != recording["files"]:
        raise SystemExit("Silesia manifest differs from the recording")
    download(files)

    # Apply only the backend change to the newer flate2 with sirocco 0.4.3.
    adapter = work / "adapter"
    subprocess.run(["git", "init", "-q", str(adapter)], check=True)
    git = ["git", "-C", str(adapter)]
    subprocess.run(git + ["fetch", "-q", "--no-tags", "--depth=1", "https://github.com/rust-lang/flate2-rs",
                          FLATE2, PARENT, ADAPTER], check=True, timeout=180)
    subprocess.run(git + ["checkout", "-q", "--detach", FLATE2], check=True)
    patch = subprocess.check_output(git + ["diff-tree", "-p", "-r", "--no-color", "--src-prefix=a/",
                                          "--dst-prefix=b/", PARENT, ADAPTER, "--", "Cargo.toml", "src"])
    subprocess.run(git + ["apply", "-"], input=patch, check=True)

    subprocess.run(["cargo", "fetch", "--locked"], cwd=race, check=True, timeout=180)
    binaries = {}
    for name in dict.fromkeys(key.split(":")[0] for key in recording["engines"]):
        print("Building", name, flush=True)
        command = ["cargo", "build", "--release", "--locked", "--offline", "--no-default-features",
                   "--features", name, "--target-dir", str(work / "target"), "--message-format=json-render-diagnostics"]
        lines = subprocess.check_output(command, cwd=race, text=True, timeout=180).splitlines()
        artifact, = [a for a in map(json.loads, lines)
                     if a["reason"] == "compiler-artifact" and a["target"]["name"] == "race" and a.get("executable")]
        dest = work / name
        shutil.copy2(artifact["executable"], dest)
        binaries[name] = sha(dest.read_bytes())
    return binaries


def verify(folder, files, expected):
    for i, path in enumerate(files):
        compressed = (folder / str(i)).read_bytes()
        decoder = zlib.decompressobj(-15)
        decoded = decoder.decompress(compressed, path.stat().st_size + 1)
        if not decoder.eof or decoder.unused_data or decoder.unconsumed_tail or decoded != path.read_bytes():
            raise SystemExit(f"{path.name}: invalid raw DEFLATE stream or incorrect contents")
        if [len(compressed), sha(compressed)] != expected[i]:
            raise SystemExit(f"{path.name}: valid stream but compressed bytes differ from the recording")


def replay(work, recording, digest, pin):
    binaries = prepare(work, recording)
    files = [CORPUS / name for name in recording["files"]]
    prefix = ["taskset", "-c", str(pin)] if pin is not None else []
    results = ROOT / "results"
    results.mkdir(exist_ok=True)
    run = Path(tempfile.mkdtemp(prefix="replay-", dir=results))
    print(run, flush=True)
    info = {
        "cpu": cpu(), "system": platform.platform(), "core": pin, "orders": recording["orders"],
        "rust": subprocess.check_output(["rustc", "-vV"], text=True, cwd=work / "race"),
        "cargo": subprocess.check_output(["cargo", "-V"], text=True, cwd=work / "race").strip(),
        "runner": sha(Path(__file__).read_bytes()), "recording": digest,
        "binary_sha256": binaries, "timeout": recording["timeout"],
        "adapter": f"{FLATE2} + {PARENT}...{ADAPTER}",
        "harness": recording["harness"], "lock": recording["lock"],
        "build": "fresh locked offline release, shared dependency cache",
        "warmup": recording["warmup"], "files": recording["files"],
    }
    (run / "environment.json").write_text(json.dumps(info, indent=2) + "\n")
    samples = {name: [] for name in recording["engines"]}
    with (run / "samples.jsonl").open("w") as log:
        for i, order in enumerate(recording["orders"], 1):
            for name in order:
                print(f"Round {i}/{len(recording['orders'])}: {name}", end=" ", flush=True)
                out = work / "out"
                out.mkdir()
                load = os.getloadavg()[0]
                engine, _, level = name.partition(":")
                command = prefix + [str(work / engine), *map(str, files)]
                warm, ns = json.loads(subprocess.check_output(command, cwd=work, timeout=recording["timeout"],
                                                              env={**os.environ, "LEVEL": level}))
                verify(out, files, recording["engines"][name]["outputs"])
                shutil.rmtree(out)
                row = {"round": i, "engine": name, "load": load, "warm": warm, "ns": ns,
                       "outputs": recording["engines"][name]["outputs"]}
                print(json.dumps(row), file=log, flush=True)
                samples[name].append(row)
                print(f"{sum(ns) / 1e9:.3f} s, outputs verified", flush=True)
    return samples


def summarize(recording, samples):
    rows = []
    rounds = list(range(1, len(recording["orders"]) + 1))
    for name, engine in recording["engines"].items():
        runs = samples[name]
        if ([r["round"] for r in runs] != rounds or len(engine["outputs"]) != 12
                or any(len(r["ns"]) != 12 or min(r["ns"]) <= 0 for r in runs)):
            raise SystemExit(f"Incomplete results for {name}")
        seconds = statistics.median(sum(r["ns"]) for r in runs) / 1e9
        codec, _, level = name.partition(":")
        label = f"{codec} {engine['version']}" + (f" level {level}" if level else "")
        rows.append((seconds, label, sum(n for n, _ in engine["outputs"])))
    print(f"{'Engine':<24} Median seconds    Output bytes")
    for seconds, label, size in sorted(rows):
        print(f"{label:<24} {seconds:14.3f} {size:15,}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--recorded", action="store_true", help="score the recording without running the engines")
    parser.add_argument("--matched-size", action="store_true",
                        help="compare ferroflate with libdeflate at levels that write similar sizes")
    parser.add_argument("--version", choices=("0.2.3", "0.2.4"), default="0.2.4",
                        help="ferroflate version to replay (default: %(default)s)")
    args = parser.parse_args()
    suffix = "" if args.version == "0.2.3" else f"-{args.version}"
    data = (ROOT / f"{'matched-size' if args.matched_size else 'five-engine'}{suffix}.json").read_bytes()
    recording = json.loads(data)
    if args.recorded:
        print("Recorded results:", recording["cpu"])
        samples = {name: engine["runs"] for name, engine in recording["engines"].items()}
    else:
        pin = os.environ.get("BENCH_CPU")
        if pin is not None and (not pin.isdecimal() or not hasattr(os, "sched_getaffinity")
                                or int(pin) not in os.sched_getaffinity(0)):
            parser.error("BENCH_CPU must name an available Linux CPU")
        with tempfile.TemporaryDirectory() as tmp:
            samples = replay(Path(tmp), recording, sha(data), pin)
        print("Local results:", cpu())
    summarize(recording, samples)


if __name__ == "__main__":
    main()
