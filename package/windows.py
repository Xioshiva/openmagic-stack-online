"""Makes the zip for whoever hosts a game on Windows: the server, the game as a web page, and the Discord bot.

    python3 package/windows.py PAGE.html PAGE_COMMIT OUT.zip

Runs on Linux and needs the target x86_64-pc-windows-gnu with MinGW, and CMake. PAGE.html is what `./bundle.sh` in
openmagic-stack-web makes. Everything else is in package/windows.
"""
import json
import os
import pathlib
import subprocess
import sys
import zipfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent
TARGET = "x86_64-pc-windows-gnu"
OURS = "git+https://github.com/Xioshiva/openmagic-stack?"
NAME = "OpenMagic-online"


def run(*command):
    return subprocess.run(command, cwd=ROOT, check=True, stdout=subprocess.PIPE, encoding="utf-8").stdout


def program(name, *more):
    """Builds it, and returns the file."""
    lines = run("cargo", "build", "--release", "--locked", "--target", TARGET, "--message-format", "json", *more).splitlines()
    made = [m["executable"] for m in map(json.loads, lines) if m.get("executable") and m["target"]["name"] == name]
    return pathlib.Path(made[-1]).read_bytes()


def licences(root, *more):
    """The licences of all libraries that end up in the program `root`, by their name."""
    about = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", TARGET, *more))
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


def main():
    page, page_commit, out = sys.argv[1:]
    if run("git", "status", "--porcelain").strip():
        sys.exit("There are changes without a commit, and the package has to name one.")
    commit = run("git", "rev-parse", "--short", "HEAD").strip()
    bot = ("--manifest-path", "discord/Cargo.toml")
    files = {
        "online-server.exe": program("online-server", "-p", "online-server"),
        "online-discord.exe": program("online-discord", *bot),
        "web/index.html": pathlib.Path(page).read_bytes(),
    }
    texts = {f.name: f.read_text(encoding="ascii") for f in (HERE / "windows").iterdir()}
    texts["README.txt"] = texts["README.txt"].replace("SERVER_COMMIT", commit).replace("PAGE_COMMIT", page_commit)
    texts["LICENSE.txt"] = (ROOT / "LICENSE").read_text(encoding="utf-8")
    all_licences = licences("online-server") | licences("online-discord", *bot)
    texts["LICENCES.txt"] = "\n".join(all_licences[name] for name in sorted(all_licences))
    files |= {name: text.replace("\n", "\r\n").encode("utf-8") for name, text in texts.items()}
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as zipped:
        for name in sorted(files):
            zipped.writestr(f"{NAME}/{name}", files[name])
    print(f"{out}: {os.path.getsize(out) / 1e6:.1f} MB from commit {commit}, with the licences of {len(all_licences)} libraries")
    for name in sorted(files):
        print(f"  {len(files[name]):>11,}  {name}")


if __name__ == "__main__":
    main()
