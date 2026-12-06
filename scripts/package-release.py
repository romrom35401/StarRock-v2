"""Build a Windows ZIP and a source ZIP from one committed revision.

Run on the Windows build machine with Python 3.11+ and the toolchain from README.
Example: python scripts/package-release.py HEAD C:\\Builds\\StarRock
The staging folder is dedicated to packaging and sits outside the repository.
"""

import argparse
from datetime import datetime, timezone
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import tarfile
import tomllib
import urllib.request
import zipfile


AGILITY = "microsoft.direct3d.d3d12.1.620.2.nupkg"
AGILITY_SHA256 = "70489669c2bbeaf318b62d72b0ac3e753d521387bfc848c9763791c4e920bfcc"
ROOT = Path(__file__).resolve().parents[1]
SHADER_REV = "85b5b41a99d7685823ce43854b5f524f3109f536"
SHADER_TARBALL_SHA256 = "3856ac7d876fd5cfa700b19211e7ffa77cb2e4fcec02600569f40073a5b16203"


def add_shader_sources(source_zip, prefix, file_time, vendor):
    """Include the matching community shader sources in the downloadable source tree."""
    project = "https://github.com/gamingwithhomie/larp"
    vendor.mkdir(parents=True, exist_ok=True)
    cached = vendor / f"larp-{SHADER_REV}.tar.gz"
    if cached.is_file():
        data = cached.read_bytes()
    else:
        with urllib.request.urlopen(f"https://codeload.github.com/gamingwithhomie/larp/tar.gz/{SHADER_REV}", timeout=90) as response:
            data = response.read()
    if hashlib.sha256(data).hexdigest() != SHADER_TARBALL_SHA256:
        raise ValueError("Community shader source archive did not match the pinned SHA-256")
    if not cached.exists():
        cached.write_bytes(data)
    result = io.BytesIO(source_zip)
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as upstream, zipfile.ZipFile(result, "a") as out:
        def append(name, content):
            entry = zipfile.ZipInfo(f"{prefix}-source/{name}", file_time)
            out.writestr(entry, content, compress_type=zipfile.ZIP_DEFLATED, compresslevel=1)

        for member in upstream:
            relative = member.name.removeprefix(f"larp-{SHADER_REV}/")
            if not member.isfile():
                continue
            if relative == "LICENSE":
                append("shaders/LICENSE", upstream.extractfile(member).read())
            elif Path(relative).parent == Path("shaders/replace"):
                append(relative, upstream.extractfile(member).read())
        append("shaders/UPSTREAM.txt", f"Replacement shaders from {project}/tree/{SHADER_REV}\nSee LICENSE for the upstream license.\n".encode())
    return result.getvalue()


def command(args, folder, env=None):
    return subprocess.check_output(args, cwd=folder, env=env)


def snapshot(source_zip, source):
    source.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(io.BytesIO(source_zip)) as archive:
        expected = set()
        for item in archive.infolist():
            if item.is_dir():
                continue
            relative = Path(*Path(item.filename).parts[1:])
            if relative.is_absolute() or ".." in relative.parts:
                raise ValueError(f"Unexpected archive path {relative}")
            target = source / relative
            expected.add(target)
            data = archive.read(item)
            if not target.is_file() or target.read_bytes() != data:
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(data)
        # The engine's build script writes only its compiled replacements here.
        generated = source / "target/shader-replace"
        unexpected = [p for p in source.rglob("*") if p.is_file() and p not in expected and p.parent != generated]
        if unexpected:
            raise RuntimeError(f"Build source contains files outside this revision: {unexpected}")


def add_notices(files, source, env):
    metadata = json.loads(command(["cargo", "metadata", "--locked", "--format-version", "1",
                                   "--filter-platform", "x86_64-pc-windows-msvc"], source, env))
    for crate in metadata["packages"]:
        if not crate["source"]:
            continue
        folder = Path(crate["manifest_path"]).parent
        prefix = "licenses/crates/" + crate["name"] + "-" + crate["version"] + "/"
        notices = [p for p in folder.iterdir() if p.is_file() and
                   p.name.upper().startswith(("LICENSE", "LICENCE", "UNLICENSE", "COPYING", "NOTICE"))]
        if not notices:
            if crate["name"] != "iced-x86" or crate["license"] != "MIT":
                raise RuntimeError(f"No notices found for {crate['name']}")
            copyright_line = next(s[3:] for s in (folder / "src/lib.rs").read_text().splitlines()
                                  if s.startswith("// Copyright"))
            template = (source / "crates/starrock-gpu/d3d12ma/LICENSE.txt").read_text()
            files[prefix + "LICENSE"] = (copyright_line + "\n\nPermission is hereby" +
                                         template.split("Permission is hereby", 1)[1]).encode()
        for notice in notices:
            files[prefix + notice.name] = notice.read_bytes()
    for name in ("crates/starrock-gpu/d3d12ma/LICENSE.txt", "crates/starrock-gpu/d3d12ma/NOTICES.txt",
                 "crates/starrock-gpu/src/nis/LICENSE.txt"):
        files["licenses/" + name] = (source / name).read_bytes()
    for name, code, marker in [
        ("AMD-Address-Library", "crates/starrock-formats/src/texture.rs", "//!"),
        ("Mesa-ACO", "crates/starrock-shader/src/gfx10/opcodes.rs", "//"),
    ]:
        lines = (source / code).read_text().splitlines()
        start = next(i for i, line in enumerate(lines) if line.startswith(marker + " Copyright"))
        last_line = "IMPLIED." if name == "AMD-Address-Library" else "SOFTWARE."
        end = next(i for i in range(start, len(lines)) if lines[i].endswith(last_line))
        files[f"licenses/{name}.txt"] = ("\n".join(s.removeprefix(marker).lstrip()
                                                   for s in lines[start:end + 1]) + "\n").encode()
    sysroot = Path(command(["rustc", "--print", "sysroot"], source).decode().strip())
    files["licenses/Rust/COPYRIGHT-library.html"] = (sysroot / "share/doc/rust/COPYRIGHT-library.html").read_bytes()


def add_agility(files, vendor, build):
    vendor.mkdir(exist_ok=True)
    package = vendor / AGILITY
    data = package.read_bytes() if package.exists() else urllib.request.urlopen(
        "https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.d3d12/1.620.2/" + AGILITY,
        timeout=120).read()
    if hashlib.sha256(data).hexdigest() != AGILITY_SHA256:
        raise RuntimeError("The Microsoft Agility package does not match the pinned SHA-256")
    if not package.exists():
        package.write_bytes(data)
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        for name in ("D3D12Core.dll", "d3d12SDKLayers.dll"):
            binary = archive.read("build/native/bin/x64/" + name)
            files["bin/D3D12/" + name] = binary
            destination = build / "D3D12" / name
            destination.parent.mkdir(exist_ok=True)
            if not destination.is_file() or destination.read_bytes() != binary:
                destination.write_bytes(binary)
        for name in ("LICENSE.txt", "distributable files.txt"):
            files["licenses/Microsoft.Direct3D.D3D12/" + name] = archive.read(name)


MFG_ARCHIVE = "MFGUnlocker-v1.7.3.zip"
MFG_SHA256 = "004a22747fd00aa0ea906b5d9a6f2f7ef35578631b7f3849da73cba811cd1222"


def mfg_plugin(package):
    if package.is_file():
        data = package.read_bytes()
    else:
        url = "https://github.com/dashdogy/MFG-Unlocker/releases/download/v1.7.3/" + MFG_ARCHIVE
        with urllib.request.urlopen(url, timeout=90) as response:
            data = response.read()
    if hashlib.sha256(data).hexdigest() != MFG_SHA256:
        raise ValueError("MFG Unlocker did not match the pinned upstream release.")
    if not package.exists():
        package.parent.mkdir(parents=True, exist_ok=True)
        package.write_bytes(data)
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        return archive.read("MFGUnlocker.dll")


STREAMLINE_ARCHIVE = "streamline-sdk-v2.14.16.zip"
STREAMLINE_SHA256 = "32041e51db0cab709a271b72a352281b690c2abbd669a827809401a5dd23956b"


def add_streamline(files, vendor):
    package = vendor / STREAMLINE_ARCHIVE
    if package.is_file():
        data = package.read_bytes()
    else:
        url = "https://github.com/NVIDIA-RTX/Streamline/releases/download/v2.14.16/" + STREAMLINE_ARCHIVE
        with urllib.request.urlopen(url, timeout=120) as response:
            data = response.read()
    if hashlib.sha256(data).hexdigest() != STREAMLINE_SHA256:
        raise ValueError("The NVIDIA Streamline SDK did not match the pinned x64 release.")
    if not package.exists():
        package.write_bytes(data)
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        for name in ("sl.interposer.dll", "sl.common.dll", "sl.dlss_g.dll", "sl.reflex.dll",
                     "sl.pcl.dll", "nvngx_dlssg.dll", "nvngx_dlss.dll"):
            files["bin/streamline/" + name] = archive.read("bin/x64/" + name)
        for name in ("license.txt", "3rd-party-licenses.md", "bin/x64/nvngx_dlss.license.txt",
                     "bin/x64/reflex.license.txt"):
            files["licenses/NVIDIA-Streamline/" + Path(name).name] = archive.read(name)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("revision")
    parser.add_argument("stage", type=Path)
    parser.add_argument("--output", type=Path, help="Folder for the two verified ZIPs.")
    args = parser.parse_args()
    stage = args.stage.resolve()
    if stage == ROOT or ROOT in stage.parents:
        parser.error("Choose a dedicated staging folder outside the repository.")
    sha = command(["git", "rev-parse", "--verify", args.revision + "^{commit}"], ROOT).decode().strip()
    manifest = command(["git", "show", f"{sha}:Cargo.toml"], ROOT)
    version = tomllib.loads(manifest.decode())["workspace"]["package"]["version"]
    epoch = int(command(["git", "show", "-s", "--format=%ct", sha], ROOT))
    file_time = datetime.fromtimestamp(epoch, timezone.utc).timetuple()[:6]
    prefix = f"StarRock-v{version}"
    source_zip = command(["git", "archive", "--format=zip", "-1", f"--prefix={prefix}-source/", sha], ROOT)
    source_zip = add_shader_sources(source_zip, prefix, file_time, stage / "vendor")
    build = stage / "build"
    source = build / "source"
    target = build / "target"
    snapshot(source_zip, source)
    env = os.environ.copy()
    env["CARGO_TARGET_DIR"] = str(target)
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join((f"--remap-path-prefix={Path.home()}=C:/build/user",
                                                  f"--remap-path-prefix={build}=C:/build/starrock"))
    subprocess.run(["cargo", "build", "--release", "--locked", "--jobs", "2", "-p", "starrock",
                    "-p", "starrock-engine"], check=True, cwd=source, env=env)
    output = args.output.resolve() if args.output else stage / f"v{version}-{sha[:8]}"
    output.mkdir(parents=True, exist_ok=True)
    files = {name: (source / name).read_bytes() for name in ("LICENSE", "README.md", "bindings.ini")}
    files["StarRock.exe"] = (target / "release/StarRock.exe").read_bytes()
    files["bin/starrock-engine.exe"] = (target / "release/starrock-engine.exe").read_bytes()
    files["START HERE.txt"] = (source / "scripts/release/START HERE.txt").read_bytes()
    files["BUILD.txt"] = f"StarRock v{version}\nSource commit {sha}\nWindows x86-64\n".encode()
    for line in (source / "scripts/release/shader-set.sha256").read_text().splitlines():
        digest, name = line.split(",")
        compiled = (source / "target/shader-replace" / name).read_bytes()
        if hashlib.sha256(compiled).hexdigest() != digest:
            raise ValueError(f"Compiled shader did not match the tested release: {name}")
        files["bin/shader-replace/" + name] = compiled
    for name in ("LICENSE", "UPSTREAM.txt"):
        files["licenses/LARP-shaders/" + name] = (source / "shaders" / name).read_bytes()
    add_notices(files, source, env)
    add_agility(files, stage / "vendor", target / "release")
    add_streamline(files, stage / "vendor")
    notices = source / "scripts/release/mfg-unlocker"
    if notices.is_dir():
        # Keep the optional plug-in menu closed until explicitly opened with F24.
        files["bin/RTX40MFG-UI.ini"] = b"[Overlay]\r\nFirstLaunchMenuShown=1\r\nToggleKey=135\r\n"
        files["bin/plugins/mfg-unlocker/MFGUnlocker.dll"] = mfg_plugin(stage / "vendor" / MFG_ARCHIVE)
        for name in ("NOTICE.md", "LICENSE.txt"):
            files["licenses/MFG-Unlocker/" + name] = (notices / name).read_bytes()
    # Check every member against the bytes from this build before publishing either ZIP locally.
    binary_zip = io.BytesIO()
    with zipfile.ZipFile(binary_zip, "w", zipfile.ZIP_DEFLATED) as archive:
        archive.comment = sha.encode()
        for name, data in sorted(files.items()):
            info = zipfile.ZipInfo("StarRock/" + name, file_time)
            archive.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=1)
    with zipfile.ZipFile(binary_zip) as archive:
        for name, data in files.items():
            if archive.read("StarRock/" + name) != data:
                raise RuntimeError(f"ZIP verification failed for {name}")
    for suffix, data in (("windows-x64", binary_zip.getvalue()), ("source", source_zip)):
        file = output / f"{prefix}-{suffix}.zip"
        if file.exists() and file.read_bytes() != data:
            raise FileExistsError(f"A different ZIP already exists at {file}")
        temp = file.with_suffix(".tmp")
        temp.write_bytes(data)
        temp.replace(file)
        print(f"{hashlib.sha256(data).hexdigest()}  {file}")


if __name__ == "__main__":
    main()
