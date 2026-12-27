"""Rehearse Comfort 1.2.0 from local tracked sources without publishing."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]
VERSION = "1.2.0"
CANDIDATE = "1.2.0-rc.1"
NIGHTLY = "nightly-2026-12-20"
MSRV = "1.89.0"
SDK = Path("clients/typescript")


def require(ok, message):
    if not ok:
        raise SystemExit(message)


def output(*args, **kwargs):
    return subprocess.check_output(args, text=True, **kwargs).strip()


def run(*args, **kwargs):
    subprocess.run(args, check=True, **kwargs)


def stage():
    # Copy the working versions of tracked files, never target, .git or local secrets.
    dest = Path(tempfile.mkdtemp(prefix="comfort-1.2.0-")).resolve()
    print(f"Scratch directory: {dest}", flush=True)
    names = subprocess.check_output(["git", "ls-files", "-z"], cwd=ROOT)
    for name in names.split(b"\0")[:-1]:
        path = Path(os.fsdecode(name))
        source = ROOT / path
        require(source.is_file() and source.resolve() == source, f"Missing or linked input: {path}")
        (dest / path).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, dest / path)

    # No lockfile regeneration. Preserve registry versions, URLs and checksums.
    for path in ("Cargo.toml", "Cargo.lock", "fuzz/Cargo.toml", "fuzz/Cargo.lock",
                 SDK / "package.json", SDK / "package-lock.json"):
        file = dest / path
        text = file.read_text()
        require(CANDIDATE in text, f"Expected {CANDIDATE} in {path}")
        file.write_text(text.replace(CANDIDATE, VERSION))
    return dest


def toolchain(version):
    # Also works when a system Cargo precedes the rustup proxies on PATH.
    cargo = Path(output("rustup", "which", "--toolchain", version, "cargo"))
    return dict(os.environ, PATH=str(cargo.parent) + os.pathsep + os.environ["PATH"],
                RUSTUP_TOOLCHAIN=version)


def rust_packages():
    metadata = json.loads(output("cargo", "metadata", "--locked", "--no-deps",
                                 "--format-version", "1"))
    members = metadata["packages"]
    require(all(p["version"] == VERSION for p in members), "Workspace version mismatch")
    public = sorted(p["name"] for p in members if p["publish"] is None)
    require(len(public) == 14 and "comfort" in public, "Review public crate list")
    run("cargo", "package", "--locked", *[arg for name in public for arg in ("-p", name)])
    for name in public:
        stem = f"{name}-{VERSION}"
        archive = Path("target/package") / (stem + ".crate")
        with tarfile.open(archive) as bundle:
            expected = ["Cargo.toml", "LICENSE", "src/lib.rs"]
            if name == "comfort":
                expected += ["tests/integration.rs", "tests/fixtures/spawn_world.json"]
            for item in expected:
                require(bundle.getmember(f"{stem}/{item}").isfile(), f"Invalid {stem}/{item}")
            require(bundle.extractfile(f"{stem}/LICENSE").read() == Path("LICENSE").read_bytes(),
                    f"License mismatch in {stem}")
        shutil.copyfile(archive, Path("packages") / archive.name)
    cli = output("cargo", "run", "--locked", "-p", "comfort-cli", "--", "--version")
    require(cli == f"comfort {VERSION}", f"CLI version mismatch: {cli}")
    print(cli, flush=True)


def npm_package():
    run("npm", "ci", "--no-audit", "--no-fund", "--ignore-scripts", cwd=SDK)
    run("npm", "test", cwd=SDK)
    run("npm", "run", "build", cwd=SDK)
    pack = ["npm", "pack", "--json", "--ignore-scripts"]
    [preview] = json.loads(output(*pack, "--dry-run", cwd=SDK))
    require(preview["id"] == f"@yanianz/comfort-client@{VERSION}", "SDK version mismatch")
    files = {entry["path"] for entry in preview["files"]}
    required = {"LICENSE", "README.md", "package.json", "dist/src/index.js", "dist/src/index.d.ts"}
    require(required <= files and all(f in required or f.startswith("dist/src/") for f in files),
            f"Unexpected SDK archive layout: {files}")
    [actual] = json.loads(output(*pack, "--pack-destination", str(Path("packages").resolve()), cwd=SDK))
    require(preview["integrity"] == actual["integrity"], "SDK dry run differs from archive")


def binaries():
    env = toolchain(NIGHTLY)
    host = output("rustc", "-vV", env=env).split("host: ")[1].splitlines()[0]
    run("bash", "tools/build-release.sh", host, env=env)
    for name in ("minimal", "gateway"):
        binary = Path("dist") / f"comfort-{name}-{host}"
        run(str(binary), "--smoke-test", timeout=60)
        bom = json.loads(binary.with_suffix(".cdx.json").read_text())
        deps = {c["name"] for c in bom["components"]}
        require(bom["bomFormat"] == "CycloneDX" and "comfort-core" in deps, "Invalid SBOM")
        require(("rusqlite" in deps) == (name == "gateway"), "Unexpected SQLite dependency")
        print(f"{binary}: {len(bom['components'])} components")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage-only", action="store_true", help="copy and rewrite versions only")
    args = parser.parse_args()
    os.chdir(stage())
    if args.stage_only:
        return
    os.environ.update(CARGO_NET_OFFLINE="true", npm_config_offline="true",
                      CARGO_TARGET_DIR=str(Path("target").resolve()),
                      CARGO_BUILD_BUILD_DIR=str(Path("target").resolve()))
    Path("packages").mkdir()
    npm_package()
    run("cargo", "check", "--workspace", "--all-targets", "--locked", env=toolchain(MSRV))
    rust_packages()
    binaries()
    files = sorted(Path("packages").iterdir()) + sorted(Path("dist").iterdir())
    with Path("SHA256SUMS.txt").open("w") as sums:
        for file in files:
            sums.write(f"{hashlib.sha256(file.read_bytes()).hexdigest()}  {file}\n")
    run("shasum", "-a", "256", "-c", "SHA256SUMS.txt")


if __name__ == "__main__":
    main()
