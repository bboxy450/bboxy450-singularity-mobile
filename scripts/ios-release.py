#!/usr/bin/env python3
# Copyright 2026 Boxy (bboxy450) and contributors.
# SPDX-License-Identifier: LicenseRef-Respectful-Slop-1.0-Draft
# Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
# Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
# Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md
"""Build, archive and upload the iPhone app to TestFlight without an Xcode project.

  ios-release.py archive   device build -> target/ios/bboxy450-term-mobile.xcarchive
  ios-release.py ipa       archive -> signed App Store IPA in target/ios/export (no upload)
  ios-release.py upload    archive -> App Store Connect (TestFlight), once per build number

Signing, the App ID and the App Store profile are handled by
`xcodebuild -exportArchive -allowProvisioningUpdates`, authenticated by an App
Store Connect API key when ASC_KEY_ID is set, else by the Apple account already
signed in to Xcode. Nobody needs to be at the Mac.
The procedure and the credential layout are in docs/testflight.md.
"""
import datetime
import json
import os
import plistlib
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "target/ios"
NAME = "bboxy450-term-mobile"
ARCHIVE = OUT / f"{NAME}.xcarchive"
TARGET = "aarch64-apple-ios"
TEAM = os.environ.get("ASC_TEAM_ID", "UQB3368A84")
BUNDLE = "com.bboxy450.term.mobile"


def sh(*args, **kw):
    print("+", " ".join(str(a) for a in args), flush=True)
    return subprocess.run([str(a) for a in args], check=True, **kw)


def out(*args):
    return subprocess.run([str(a) for a in args], check=True, capture_output=True, text=True).stdout.strip()


def build_number():
    # Monotonic on main and traceable to a commit: the commit count.
    return os.environ.get("BUILD") or out("git", "-C", ROOT, "rev-list", "--count", "HEAD")


def sdk():
    return out("xcrun", "--sdk", "iphoneos", "--show-sdk-path")


def archive():
    if out("git", "-C", ROOT, "status", "--porcelain", "--untracked-files=no") and not os.environ.get("ALLOW_DIRTY"):
        sys.exit("refusing to archive a dirty tree (set ALLOW_DIRTY=1 for a local dry run)")
    env = dict(os.environ, SDKROOT=sdk(), IPHONEOS_DEPLOYMENT_TARGET="17.0")
    sh("cargo", "build", "--locked", "--release", "--target", TARGET, env=env, cwd=ROOT)

    if ARCHIVE.exists():
        shutil.rmtree(ARCHIVE)
    app = ARCHIVE / "Products/Applications" / f"{NAME}.app"
    app.mkdir(parents=True)
    for f in ("LICENSE", "ATTRIBUTION.md"):
        shutil.copy(ROOT / f, app / f)
    sh("xcrun", "--sdk", "iphoneos", "clang", "-Wl,-S", "-target", "arm64-apple-ios17.0",
       "-isysroot", sdk(), "-fobjc-arc", ROOT / "apps/ios/main.m",
       ROOT / f"target/{TARGET}/release/libbboxy450_term_mobile.a",
       *[x for fw in ("UIKit", "Foundation", "Metal", "QuartzCore", "CoreGraphics", "CoreText",
                      "CoreFoundation", "IOSurface", "Security",
                      "ImageIO", "Speech", "AVFoundation", "PhotosUI", "UniformTypeIdentifiers") for x in ("-framework", fw)],
       "-o", app / NAME)

    partial = OUT / "assets-partial.plist"
    sh("xcrun", "actool", ROOT / "apps/ios/Assets.xcassets", "--compile", app,
       "--platform", "iphoneos", "--minimum-deployment-target", "17.0",
       "--target-device", "iphone", "--app-icon", "AppIcon",
       "--output-partial-info-plist", partial, "--output-format", "human-readable-text")

    with open(ROOT / "apps/ios/Info.plist", "rb") as f:
        info = plistlib.load(f)
    with open(partial, "rb") as f:
        info.update(plistlib.load(f))
    version = info["CFBundleShortVersionString"]
    build = build_number()
    info.update({
        "CFBundleVersion": build,
        "CFBundleSupportedPlatforms": ["iPhoneOS"],
        "CFBundleDevelopmentRegion": "en",
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundleDisplayName": "bboxy",
        "LSRequiresIPhoneOS": True,
        "ITSAppUsesNonExemptEncryption": False,
        "UIRequiredDeviceCapabilities": ["arm64", "metal"],
        # The App Store validator reads the toolchain from these keys.
        "DTPlatformName": "iphoneos",
        "DTPlatformVersion": out("xcrun", "--sdk", "iphoneos", "--show-sdk-version"),
        "DTSDKName": "iphoneos" + out("xcrun", "--sdk", "iphoneos", "--show-sdk-version"),
        "DTSDKBuild": out("xcrun", "--sdk", "iphoneos", "--show-sdk-build-version"),
        "DTPlatformBuild": out("xcrun", "--sdk", "iphoneos", "--show-sdk-build-version"),
        "DTXcode": xcode_version(),
        "DTXcodeBuild": out("xcodebuild", "-version").splitlines()[-1].split()[-1],
        "DTCompiler": "com.apple.compilers.llvm.clang.1_0",
        "BuildMachineOSBuild": out("sw_vers", "-buildVersion"),
    })
    with open(app / "Info.plist", "wb") as f:
        plistlib.dump(info, f, fmt=plistlib.FMT_BINARY)
    # Development signature for the archive; export re-signs for distribution.
    sh("codesign", "--force", "--sign", "-", "--timestamp=none", app)

    with open(ARCHIVE / "Info.plist", "wb") as f:
        plistlib.dump({
            "ApplicationProperties": {
                "ApplicationPath": f"Applications/{NAME}.app",
                "Architectures": ["arm64"],
                "CFBundleIdentifier": info["CFBundleIdentifier"],
                "CFBundleShortVersionString": version,
                "CFBundleVersion": build,
                "Team": TEAM,
            },
            "ArchiveVersion": 2,
            "CreationDate": datetime.datetime.now(datetime.timezone.utc).replace(tzinfo=None),
            "Name": NAME,
            "SchemeName": NAME,
        }, f)
    commit = out("git", "-C", ROOT, "rev-parse", "HEAD")
    (OUT / "archive.json").write_text(json.dumps(
        {"version": version, "build": build, "commit": commit, "archive": str(ARCHIVE)}, indent=2) + "\n")
    print(f"archived {info['CFBundleIdentifier']} {version} ({build}) from {commit} at {ARCHIVE}")


def xcode_version():
    # "Xcode 27.0" -> "2700", "Xcode 26.1.1" -> "2611"
    parts = (out("xcodebuild", "-version").splitlines()[0].split()[1].split(".") + ["0", "0"])[:3]
    return f"{int(parts[0])}{parts[1]}{parts[2]}"


def key_args():
    key_id, issuer = os.environ.get("ASC_KEY_ID"), os.environ.get("ASC_ISSUER_ID")
    if not key_id:
        print("ASC_KEY_ID unset: using the Apple account signed in to Xcode", flush=True)
        return []
    if not issuer:
        sys.exit("ASC_KEY_ID needs ASC_ISSUER_ID (see docs/testflight.md)")
    path = Path(os.environ.get("ASC_KEY_PATH")
                or Path.home() / f".appstoreconnect/private_keys/AuthKey_{key_id}.p8")
    if not path.is_file():
        sys.exit(f"missing App Store Connect key {path}")
    return ["-authenticationKeyPath", path, "-authenticationKeyID", key_id,
            "-authenticationKeyIssuerID", issuer]


def export(destination):
    if not ARCHIVE.exists():
        sys.exit("no archive; run `make ios-archive` first")
    options = OUT / f"export-{destination}.plist"
    with open(options, "wb") as f:
        plistlib.dump({
            "method": "app-store-connect",
            "destination": destination,
            "teamID": TEAM,
            "signingStyle": "automatic",
            "manageAppVersionAndBuildNumber": False,
            "uploadSymbols": False,
        }, f)
    path = OUT / "export"
    if path.exists():
        shutil.rmtree(path)
    log = OUT / f"{destination}.log"
    args = ["xcodebuild", "-exportArchive", "-archivePath", ARCHIVE, "-exportOptionsPlist", options,
            "-exportPath", path, "-allowProvisioningUpdates", *key_args()]
    print("+", " ".join(str(a) for a in args), flush=True)
    with log.open("w") as writer:
        proc = subprocess.Popen([str(a) for a in args], stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT, text=True)
        for line in proc.stdout:
            sys.stdout.write(line)
            writer.write(line)
        status = proc.wait()
        writer.write(f"exit={status}\n")
    if status:
        sys.exit(f"{destination} failed (exit {status}); see {log}")
    print(f"{destination}: done; see {log}")


def main():
    command = sys.argv[1] if len(sys.argv) > 1 else ""
    OUT.mkdir(parents=True, exist_ok=True)
    if command == "archive":
        archive()
    elif command == "ipa":
        export("export")
    elif command == "upload":
        export("upload")
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
