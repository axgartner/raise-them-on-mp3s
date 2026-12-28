import hashlib
import os
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.request
import zipfile
from pathlib import Path


TARGETS = {
    "macos-arm64": ("aarch64-apple-darwin", "ca251cc3a3e5372d6e3e45fe897f618b85b810996d23397d5c07c2581e7d0b85"),
    "macos-x64": ("x86_64-apple-darwin", "23cf3f22b41bed39eb3b417f75420125241a6813f82d2e13c582b3d7da54f26c"),
    "windows-x64": ("x86_64-pc-windows-msvc", "a450f28de01bcad49005eb4a1963883e871c19a0a1f642292882e5d079f3482d"),
}
YT_DLP = "2026.12.12"
DENO = "v2.9.10"


def fetch(url, dest, digest=None):
    if not dest.is_file():
        partial = dest.with_suffix(dest.suffix + ".part")
        request = urllib.request.Request(url, headers={"User-Agent": "MusicGrab-release"})
        with urllib.request.urlopen(request, timeout=120) as response, partial.open("wb") as out:
            shutil.copyfileobj(response, out)
        partial.replace(dest)
    if digest and hashlib.sha256(dest.read_bytes()).hexdigest() != digest:
        raise ValueError(f"Checksum mismatch: {dest}")
    return dest


def tools(target, work):
    triple, deno_hash = TARGETS[target]
    tools = work / "bin"
    licenses = work / "licenses"
    tools.mkdir(parents=True, exist_ok=True)
    licenses.mkdir(exist_ok=True)
    windows = target.startswith("windows")
    ext = ".exe" if windows else ""
    asset = "yt-dlp.exe" if windows else "yt-dlp_macos"
    yt_hash = (
        "4ecf269cf8d492df9a1e5c8b52658a2b531bb18cb7739045229707fa3d8c76b6" if windows else
        "1f5896e8d8f6a29c97ce1b9831923284cbe852d086a52b9d7286065e5bbed619"
    )
    fetch(f"https://github.com/yt-dlp/yt-dlp/releases/download/{YT_DLP}/{asset}", tools / f"yt-dlp{ext}", yt_hash)
    deno_zip = f"deno-{triple}.zip"
    archive = fetch(f"https://github.com/denoland/deno/releases/download/{DENO}/{deno_zip}", work / deno_zip, deno_hash)
    with zipfile.ZipFile(archive) as source, (tools / f"deno{ext}").open("wb") as out:
        with source.open(f"deno{ext}") as file:
            shutil.copyfileobj(file, out)
    for tool in (tools / f"yt-dlp{ext}", tools / f"deno{ext}"):
        tool.chmod(0o755)
    yt_raw = f"https://raw.githubusercontent.com/yt-dlp/yt-dlp/{YT_DLP}"
    fetch(f"{yt_raw}/LICENSE", licenses / "yt-dlp.txt")
    fetch(f"{yt_raw}/THIRD_PARTY_LICENSES.txt", licenses / "yt-dlp-third-party.txt")
    fetch(f"https://raw.githubusercontent.com/denoland/deno/{DENO}/LICENSE.md", licenses / "Deno.txt")
    shutil.copyfile("LICENSE", licenses / "MusicGrab.txt")
    (licenses / "Sources.txt").write_text(
        f"FFmpeg 9.1 and LAME 3.100: MusicGrab-ThirdParty-source.zip (on the same release).\n"
        f"yt-dlp {YT_DLP}: https://github.com/yt-dlp/yt-dlp/tree/{YT_DLP}\n"
        f"yt-dlp's bundled components: see yt-dlp-third-party.txt for sources and notices.\n"
        f"Deno {DENO}: https://github.com/denoland/deno/tree/{DENO}\n",
        encoding="utf-8",
    )


def package(target, work, binary, dist, version):
    dist.mkdir(parents=True, exist_ok=True)
    archive = dist / f"MusicGrab-{target}.zip"
    licenses = work / "licenses"
    for name in ("MusicGrab", "FFmpeg", "LAME", "yt-dlp", "yt-dlp-third-party", "Deno", "Sources"):
        if not (licenses / f"{name}.txt").is_file():
            raise FileNotFoundError(f"Missing license notice: {name}")
    if target.startswith("macos"):
        app = work / "MusicGrab.app"
        contents = app / "Contents"
        executable = contents / "MacOS/MusicGrab"
        executable.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(binary, executable)
        shutil.copytree(work / "bin", contents / "Resources/bin", dirs_exist_ok=True)
        shutil.copytree(licenses, contents / "Resources/Licenses", dirs_exist_ok=True)
        arch = "arm64" if target.endswith("arm64") else "x86_64"
        for path in [executable, *(contents / "Resources/bin").iterdir()]:
            check_macos_binary(path, arch)
        bundle_version = version.split("-", 1)[0]
        (contents / "Info.plist").write_bytes(plistlib.dumps({
            "CFBundleExecutable": "MusicGrab",
            "CFBundleIdentifier": "org.raisethemonmp3s.musicgrab",
            "CFBundleName": "MusicGrab",
            "CFBundlePackageType": "APPL",
            "CFBundleShortVersionString": bundle_version,
            "CFBundleVersion": bundle_version,
            "LSMinimumSystemVersion": "12.0",
            "NSHighResolutionCapable": True,
        }))
        subprocess.run(["codesign", "--force", "--sign", "-", app], check=True)
        subprocess.run(["codesign", "--verify", "--strict", "--deep", app], check=True)
        archive.unlink(missing_ok=True)
        subprocess.run(["ditto", "-c", "-k", "--keepParent", app, archive], check=True)
    else:
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as out:
            out.write(binary, "MusicGrab.exe")
            for path in sorted(licenses.glob("*.txt")):
                out.write(path, f"Licenses/{path.name}")

    with tempfile.TemporaryDirectory(prefix="Unpacked test ", dir=work) as check:
        smoke_test(target, archive, Path(check))
    print(f"Verified {archive}: bundled tools and tagged MP3 export")

    if target == "macos-arm64":
        with zipfile.ZipFile(dist / "MusicGrab-ThirdParty-source.zip", "w", zipfile.ZIP_DEFLATED) as out:
            for file in ("ffmpeg-9.1.tar.xz", "lame_3.100.orig.tar.gz"):
                out.write(work / file, file)
            out.write("scripts/build-ffmpeg.sh", "build-ffmpeg.sh")
            for path in sorted(licenses.glob("*.txt")):
                out.write(path, f"Licenses/{path.name}")


def check_macos_binary(path, arch):
    build = subprocess.check_output(["xcrun", "vtool", "-arch", arch, "-show-build", path], text=True)
    minimum = re.search(r"^\s*(?:minos|version)\s+(\d+(?:\.\d+)+)\s*$", build, re.MULTILINE)
    if not minimum or tuple(map(int, minimum[1].split("."))) > (12, 0, 0):
        raise ValueError(f"{path.name} does not target macOS 12 or earlier: {build}")
    libraries = subprocess.check_output(["otool", "-arch", arch, "-L", path], text=True)
    for line in libraries.splitlines()[1:]:
        if not line.strip().startswith(("/System/Library/", "/usr/lib/")):
            raise ValueError(f"{path.name} needs a non-system library: {line.strip()}")


def smoke_test(target, archive, check):
    env = os.environ.copy()
    if target.startswith("macos"):
        subprocess.run(["ditto", "-x", "-k", archive, check], check=True)
        executable = check / "MusicGrab.app/Contents/MacOS/MusicGrab"
        env["PATH"] = "/usr/bin:/bin"
    else:
        with zipfile.ZipFile(archive) as source:
            source.extractall(check)
        executable = check / "MusicGrab.exe"
        env["PATH"] = str(Path(env["SYSTEMROOT"]) / "System32")
    smoke = subprocess.run([executable, "--self-test"], cwd=check, env=env, capture_output=True, timeout=120)
    if smoke.returncode:
        sys.stderr.buffer.write(smoke.stderr)
        smoke.check_returncode()


if __name__ == "__main__":
    action, target, work, *args = sys.argv[1:]
    if action == "tools":
        tools(target, Path(work).resolve())
    elif action == "package":
        binary, dist, version = args
        package(target, Path(work).resolve(), Path(binary).resolve(), Path(dist).resolve(), version)
    else:
        raise SystemExit(f"Unknown action: {action}")
