"""Makes the package for whoever hosts a game: the server, the game as a web page, and the Discord bot.

    python3 package/package.py PAGE.html PAGE_COMMIT OUT.zip       for Windows
    python3 package/package.py PAGE.html PAGE_COMMIT OUT.tar.gz    for Linux

Runs on Linux. PAGE.html is what `./bundle.sh` in openmagic-stack-web makes. Both need CMake. The one for Windows needs the
target x86_64-pc-windows-gnu with MinGW; the one for Linux needs `pip install cargo-zigbuild ziglang`, so that the programs
also start on a Linux that is older than this one.

The texts are for both systems. A line that begins with "windows|" or "linux|" is only for that one.
"""
import gzip
import io
import json
import os
import pathlib
import subprocess
import sys
import tarfile
import zipfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent
TARGETS = {"windows": "x86_64-pc-windows-gnu", "linux": "x86_64-unknown-linux-gnu", "page": "wasm32-unknown-unknown"}
# The oldest glibc that the programs for Linux start with. README.txt names it, too.
GLIBC = "2.31"
OURS = "git+https://github.com/Xioshiva/openmagic-stack?"
NAME = "OpenMagic-online"


def run(*command):
    return subprocess.run(command, cwd=ROOT, check=True, stdout=subprocess.PIPE, encoding="utf-8").stdout


def program(system, name, *more):
    """Builds it, and returns the file."""
    how = {"windows": ["build", "--target", TARGETS[system]], "linux": ["zigbuild", "--target", f"{TARGETS[system]}.{GLIBC}"]}[system]
    lines = run("cargo", *how, "--release", "--locked", "--message-format", "json", *more).splitlines()
    made = [m["executable"] for m in map(json.loads, lines) if m.get("executable") and m["target"]["name"] == name]
    return pathlib.Path(made[-1]).read_bytes()


def licences(system, root, *more):
    """The licences of all libraries that end up in `root`, by their name."""
    about = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", TARGETS[system], *more))
    nodes = {node["id"]: node for node in about["resolve"]["nodes"]}
    used, todo = set(), [p["id"] for p in about["packages"] if p["name"] == root]
    while todo:
        one = todo.pop()
        if one not in used:
            used.add(one)
            todo += [d["pkg"] for d in nodes[one]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    out = {}
    for package in about["packages"]:
        # This project and the rules engine are under the GPL in LICENSE.
        if package["id"] not in used or not package["source"] or package["source"].startswith(OURS):
            continue
        title = f"{package['name']} {package['version']}"
        folder = pathlib.Path(package["manifest_path"]).parent
        # Opus is a library in C inside another package.
        files = sorted(f for f in [*folder.iterdir(), *folder.glob("opus/*")] if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE")))
        texts = [f.read_text(encoding="utf-8", errors="replace").strip() + "\n" for f in files]
        out[title] = "\n".join([f"{title}\n{'=' * len(title)}\nLicence: {package['license']}\n{package['repository'] or ''}\n", *texts])
    return out


def page_licences():
    """The licences of all libraries in the rules engine of the page, which has the engine that the server has."""
    about = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))
    core = next(pathlib.Path(p["manifest_path"]) for p in about["packages"] if p["name"] == "rules-core")
    return licences("page", "rules-wasm", "--manifest-path", str(core.parent.parent / "wasm" / "Cargo.toml"))


def common_licences(system):
    """Those of what the compilers add to every program."""
    rust = pathlib.Path(run("rustc", "--print", "sysroot").strip()) / "share/doc/rust/COPYRIGHT-library.html"
    out = {"LICENCES-RUST.html": rust.read_bytes()}
    if system == "windows":
        out["LICENCES-MINGW.txt"] = pathlib.Path("/usr/share/doc/mingw-w64-common/copyright").read_bytes()
    return out


def text(path, system):
    """A text of ours, with the lines for this system."""
    lines = path.read_text(encoding="ascii").splitlines()
    others = tuple(f"{other}|" for other in TARGETS if other != system)
    return "".join(line.removeprefix(f"{system}|") + "\n" for line in lines if not line.startswith(others))


def pack(out, files, starts):
    """Writes the files into a folder in `out`. Those in `starts` are programs."""
    if out.endswith(".zip"):
        with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as zipped:
            for name in sorted(files):
                zipped.writestr(f"{NAME}/{name}", files[name])
        return
    with gzip.open(out, "wb", compresslevel=9) as zipped, tarfile.open(fileobj=zipped, mode="w") as tar:
        for name in sorted(files):
            about = tarfile.TarInfo(f"{NAME}/{name}")
            about.size = len(files[name])
            about.mode = 0o755 if name in starts else 0o644
            about.mtime = int(run("git", "log", "-1", "--format=%ct"))
            tar.addfile(about, io.BytesIO(files[name]))


def main():
    page, page_commit, out = sys.argv[1:]
    system = {"zip": "windows", "gz": "linux"}[out.split(".")[-1]]
    if run("git", "status", "--porcelain").strip():
        sys.exit("There are changes without a commit, and the package has to name one.")
    commit = run("git", "rev-parse", "--short", "HEAD").strip()
    bot = ("--manifest-path", "discord/Cargo.toml")
    end = ".exe" if system == "windows" else ""
    files = {
        f"online-server{end}": program(system, "online-server", "-p", "online-server"),
        f"online-discord{end}": program(system, "online-discord", *bot),
    }
    texts = {f.name: f.read_text(encoding="ascii") for f in (HERE / system).iterdir()}
    starts = {*files, *texts}
    texts |= {name: text(HERE / name, system) for name in ("README.txt", "DISCORD.txt")}
    texts["README.txt"] = texts["README.txt"].replace("SERVER_COMMIT", commit).replace("PAGE_COMMIT", page_commit)
    texts["LICENSE.txt"] = (ROOT / "LICENSE").read_text(encoding="utf-8")
    all_licences = licences(system, "online-server") | licences(system, "online-discord", *bot) | page_licences()
    texts["LICENCES.txt"] = "\n".join(all_licences[name] for name in sorted(all_licences))
    newline = "\r\n" if system == "windows" else "\n"
    files |= {name: words.replace("\n", newline).encode("utf-8") for name, words in texts.items()}
    files |= common_licences(system)
    files["web/index.html"] = pathlib.Path(page).read_bytes()
    pack(out, files, starts)
    print(f"{out}: {os.path.getsize(out) / 1e6:.1f} MB from commit {commit}, with the licences of {len(all_licences)} libraries")
    for name in sorted(files):
        print(f"  {len(files[name]):>11,}  {name}")


if __name__ == "__main__":
    main()
