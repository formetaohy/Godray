#!/usr/bin/env python3
import argparse
import os
import re
import shutil
import subprocess
import tempfile
import zipfile
from pathlib import Path


def find_sdk(explicit):
    candidates = [explicit, os.environ.get("ANDROID_HOME"), os.environ.get("ANDROID_SDK_ROOT")]
    for candidate in candidates:
        if candidate and Path(candidate).is_dir():
            return Path(candidate)
    raise SystemExit(
        "lampas: set ANDROID_HOME or ANDROID_SDK_ROOT to an Android SDK, or pass --sdk"
    )


def find_tool(build_tools, name):
    suffix = ".exe" if os.name == "nt" else ""
    path = build_tools / f"{name}{suffix}"
    if not path.is_file():
        raise SystemExit(f"lampas: missing Android build tool {path}")
    return path


def latest_build_tools(sdk):
    root = sdk / "build-tools"
    versions = []
    if root.is_dir():
        for entry in root.iterdir():
            if entry.is_dir() and all(part.isdigit() for part in entry.name.split(".")):
                versions.append(
                    (tuple(int(part) for part in entry.name.split(".")), entry)
                )
    if not versions:
        raise SystemExit(f"lampas: no Android build-tools found under {root}")
    return max(versions, key=lambda item: item[0])[1]


def latest_platform(sdk):
    root = sdk / "platforms"
    platforms = []
    if root.is_dir():
        for entry in root.iterdir():
            match = re.fullmatch(r"android-(\d+)", entry.name)
            if match and (entry / "android.jar").is_file():
                platforms.append((int(match.group(1)), entry / "android.jar"))
    if not platforms:
        raise SystemExit(f"lampas: no Android platform android.jar found under {root}")
    return max(platforms, key=lambda item: item[0])[1]


def workspace_version(repo):
    text = (repo / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(
        r'(?ms)^\[workspace\.package\]\s*.*?^version\s*=\s*"([^"]+)"', text
    )
    if not match:
        raise SystemExit("lampas: cannot read workspace version from Cargo.toml")
    return match.group(1)


def run(*command):
    subprocess.run([str(part) for part in command], check=True)


def java_tool(name):
    found = shutil.which(name)
    if found:
        return found
    home = os.environ.get("JAVA_HOME")
    if home:
        suffix = ".exe" if os.name == "nt" else ""
        candidate = Path(home) / "bin" / f"{name}{suffix}"
        if candidate.is_file():
            return str(candidate)
    return None


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--abi", required=True, choices=["arm64-v8a", "x86_64"])
    parser.add_argument("--native", required=True)
    parser.add_argument("--output", required=True)
    parser.add_argument("--sdk")
    parser.add_argument("--version")
    options = parser.parse_args()

    script_dir = Path(__file__).resolve().parent
    repo = script_dir.parents[1]
    native = Path(options.native).resolve()
    if not native.is_file():
        raise SystemExit(f"lampas: native replay library {native} does not exist")
    output = Path(options.output).resolve()
    output.parent.mkdir(parents=True, exist_ok=True)
    sdk = find_sdk(options.sdk)
    build_tools = latest_build_tools(sdk)
    android_jar = latest_platform(sdk)
    aapt2 = find_tool(build_tools, "aapt2")
    zipalign = find_tool(build_tools, "zipalign")
    java = java_tool("java")
    javac = java_tool("javac")
    keytool = java_tool("keytool")
    for name, program in [("java", java), ("javac", javac), ("keytool", keytool)]:
        if not program:
            raise SystemExit(f"lampas: {name} is required to build the replay helper APK")
    d8_jar = build_tools / "lib" / "d8.jar"
    apksigner_jar = build_tools / "lib" / "apksigner.jar"
    for jar in [d8_jar, apksigner_jar]:
        if not jar.is_file():
            raise SystemExit(f"lampas: missing Android build tool library {jar}")
    version = options.version or workspace_version(repo)

    temporary = Path(tempfile.mkdtemp(prefix="lampas-replay-apk-"))
    try:
        classes = temporary / "classes"
        dex = temporary / "dex"
        classes.mkdir()
        dex.mkdir()
        sources = sorted((script_dir / "java").rglob("*.java"))
        run(
            javac,
            "--release",
            "8",
            "-encoding",
            "UTF-8",
            "-classpath",
            android_jar,
            "-d",
            classes,
            *sources,
        )
        class_files = sorted(classes.rglob("*.class"))
        run(
            java,
            "-cp",
            d8_jar,
            "com.android.tools.r8.D8",
            "--release",
            "--min-api",
            "26",
            "--lib",
            android_jar,
            "--output",
            dex,
            *class_files,
        )
        manifest_text = (script_dir / "AndroidManifest.xml").read_text(encoding="utf-8")
        manifest = temporary / "AndroidManifest.xml"
        manifest.write_text(
            manifest_text.replace("@VERSION@", version), encoding="utf-8"
        )
        unsigned = temporary / "unsigned.apk"
        run(
            aapt2,
            "link",
            "--manifest",
            manifest,
            "-I",
            android_jar,
            "-o",
            unsigned,
        )
        with zipfile.ZipFile(unsigned, "a", compression=zipfile.ZIP_DEFLATED) as apk:
            apk.write(dex / "classes.dex", "classes.dex")
            apk.write(native, f"lib/{options.abi}/liblampas_replay.so")
        aligned = temporary / "aligned.apk"
        run(zipalign, "-f", "4", unsigned, aligned)
        keystore = temporary / "lampas.p12"
        run(
            keytool,
            "-genkeypair",
            "-keystore",
            keystore,
            "-storetype",
            "PKCS12",
            "-storepass",
            "lampas",
            "-keypass",
            "lampas",
            "-alias",
            "lampas",
            "-keyalg",
            "RSA",
            "-keysize",
            "2048",
            "-validity",
            "10000",
            "-dname",
            "CN=Lampas Replay",
            "-noprompt",
        )
        output.unlink(missing_ok=True)
        run(
            java,
            "-jar",
            apksigner_jar,
            "sign",
            "--ks",
            keystore,
            "--ks-pass",
            "pass:lampas",
            "--key-pass",
            "pass:lampas",
            "--out",
            output,
            aligned,
        )
        run(java, "-jar", apksigner_jar, "verify", output)
    finally:
        shutil.rmtree(temporary, ignore_errors=True)
    print(f"packaged {output}")


if __name__ == "__main__":
    main()
