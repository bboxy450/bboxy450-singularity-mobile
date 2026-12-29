<!--
Copyright 2026 Boxy (bboxy450) and contributors.
SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md
-->
# Shipping the iPhone app to TestFlight

Any harness can run this on this Mac with nobody at it. There is no Xcode project:
`scripts/ios-release.py` builds the app, puts it in an `.xcarchive`, and gives
the archive to `xcodebuild -exportArchive`, which handles signing and uploading.

```sh
git submodule update --init
make ios-smoke     # the app launches and draws the Inbox on the newest simulator
make testflight    # clean-tree archive, then one upload to App Store Connect
```

## What is fixed

| Fact | Value |
| --- | --- |
| Bundle ID | `com.bboxy450.term.mobile` (`apps/ios/Info.plist`) |
| Name on the home screen | `Singularity` (`CFBundleDisplayName` in the app plist) |
| Team | `UQB3368A84`, Wild Honey on the Porch, LLC (`ASC_TEAM_ID` overrides it) |
| Version | `CFBundleShortVersionString` in `apps/ios/Info.plist` (0.1.0) |
| Build number | `git rev-list --count HEAD`, or `BUILD=n` to override it. Apple refuses a number it has already received |
| Icon | `apps/ios/Assets.xcassets/AppIcon.appiconset/icon-1024.png`, the bboxy face, opaque, 1024 px |
| Encryption | `ITSAppUsesNonExemptEncryption = false`, so App Store Connect asks no export-compliance question |

## The steps

1. **`make ios-archive`** refuses a dirty tree (`ALLOW_DIRTY=1` permits a local dry run, which must never be uploaded).
   It builds `aarch64-apple-ios` with `--release` and links `apps/ios/main.m`
   with clang. `actool` compiles the icon. The script writes `Info.plist`,
   including the `DT*` toolchain keys that the App Store validator checks,
   and signs ad hoc. The result is `target/ios/bboxy450-singularity-mobile.xcarchive`, and
   `target/ios/archive.json` records the version, build number and commit.
2. **`make ios-ipa`** (optional) exports a signed App Store IPA to
   `target/ios/export/` without uploading it. This checks signing on its own:

   ```sh
   unzip -q target/ios/export/*.ipa -d /tmp/ipa
   codesign --verify --deep --strict /tmp/ipa/Payload/*.app
   codesign -d --entitlements - --xml /tmp/ipa/Payload/*.app | plutil -p -
   ```

   Expect `Apple Distribution: Wild Honey on the Porch, LLC (UQB3368A84)`,
   `beta-reports-active = true` and `get-task-allow = false`.
3. **`make testflight`** archives the tree, then exports it with
   `destination = upload`, `signingStyle = automatic` and
   `-allowProvisioningUpdates`. If the App ID or the App Store profile is
   missing, Xcode creates it. The output is saved to `target/ios/upload.log`, and an
   upload succeeded only if that log contains `EXPORT SUCCEEDED` and `exit=0`.
   Upload each build number only once. To upload
   again, land a new commit, which gives a new build number.
4. App Store Connect processes the build in about 5 to 30 minutes. Internal
   testers in the app's TestFlight group get each build when processing
   finishes. External testers need Beta App Review.

## Credentials

The export uses the first of these that is available:

1. **An App Store Connect API key.** This is the best choice for unattended
   runs. Set `ASC_KEY_ID` and `ASC_ISSUER_ID`, and put the key at
   `~/.appstoreconnect/private_keys/AuthKey_<ASC_KEY_ID>.p8`, or point
   `ASC_KEY_PATH` at it. The key needs the App Manager or Admin role. It never
   goes into Git.
2. **The Apple account signed in to Xcode** (Settings → Accounts). On
   2026-12-07 this account exported a signed IPA without any prompt. Its
   session expires every few weeks. When it does, the export fails with an
   "expired credentials" or "Sign in" error. Signing in again needs the
   account owner, so report that error. Do not retry, and do not edit the
   keychain.

## One-time setup in App Store Connect

Done on 2026-12-07: app `bboxy`, Apple ID 6844218018, internal group `bboxy`.
Creating an app opens an Agreement Update dialog whenever Apple has a new
Developer Program License Agreement. Only the Account Holder can accept it, on
the Wild Honey on the Porch, LLC team at https://developer.apple.com/account.

An upload needs an App Store Connect app record for the bundle ID. The API
cannot create one, so someone signed in creates it once in the website under
Apps → + → New App, with these values: platform iOS, name `bboxy`, primary
language English (U.S.), bundle ID `com.bboxy450.term.mobile`, and SKU
`bboxy450-term-mobile`. Then, under TestFlight → Internal Testing, add a
group and its testers. Without the record, the upload fails with "No
suitable application records were found".

## Failures

| Message | Meaning and action |
| --- | --- |
| `No suitable application records were found` | The app record is missing. Create it once (see above) |
| `The bundle version must be higher than the previously uploaded version` | That build number is already used. Land a new commit, or pass `BUILD=` with a higher number |
| Expired account, `Sign in`, or `401` | Credentials. Report it to the operator, or switch to an API key |
| The app crashes at launch on iOS 27 with `UIApplicationEvaluateRuntimeIssueForNoSceneLifecycleAdoption` | The `UIApplicationSceneManifest` in `Info.plist` or the scene delegate in `main.m` is missing |
| Invalid icon or missing `CFBundleIcons` | `actool` did not run, or the PNG has an alpha channel |

## Record every upload

Each upload gets one line in this table, with the version, build number,
commit and the TestFlight state you saw.

| Date | Version (build) | Commit | State |
| --- | --- | --- | --- |
| 2026-12-07 | 0.1.0 (6) | 6f77aab | Uploaded (`EXPORT SUCCEEDED`, exit 0); Processing in TestFlight. App `bboxy`, Apple ID 6844218018, internal group `bboxy` (gonzih@gmail.com, automatic distribution) |
| 2026-12-08 | 0.1.0 (17) | b6fae05 | Uploaded (`EXPORT SUCCEEDED`, exit 0). Apple reported processing at 15:14 PST. |
| 2026-12-08 | 0.1.0 (19) | f89f5d5 | Uploaded (`EXPORT SUCCEEDED`, exit 0). Apple reported processing at 18:04 PST. |
| 2026-12-09 | 0.1.0 (23) | b1e7426 | Uploaded (\`EXPORT SUCCEEDED\`, exit 0). |
| 2026-12-09 | 0.1.0 (25) | d5f00a2 | Uploaded (`EXPORT SUCCEEDED`, exit 0). |
| 2026-12-09 | 0.1.0 (27) | 2bae027 | Uploaded (`EXPORT SUCCEEDED`, exit 0). |
| 2026-12-11 | 0.1.0 (31) | 9ca52bc9 | Uploaded (`EXPORT SUCCEEDED`, exit 0). Task documents include running WASM. |
| 2026-12-29 | 0.3.22 (69) | 0cb9429 | Upload succeeded. Apple reported processing at 04:15 PST. |
