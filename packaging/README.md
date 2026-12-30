# Releasing Glyphbind

Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

## First release, step by step

1. **Put the project on GitHub.** In the project folder:

       git init -b main
       git add .
       git commit -m "Glyphbind 0.1.0"
       git remote add origin https://github.com/OWNER/REPO.git
       git push -u origin main

   `.gitignore` keeps `target/` and `dist/` out and keeps `Cargo.lock` in (the release builds
   use `--locked`, so it must be committed).
2. **Check the build.** The *build* workflow runs on every push: Windows, macOS and Linux,
   build and tests. Wait until it is green under the repository's *Actions* tab.
3. **Make the release.**

       git tag v0.1.0
       git push origin v0.1.0

   The *release* workflow (about 30–40 minutes) builds every package on GitHub's Windows, macOS
   and Linux machines and makes a **draft** release. Open *Releases*, check the files, then
   **Publish release**.
4. **The website (Vercel).** At vercel.com: *Add New → Project → Import* the same GitHub
   repository and press *Deploy*. Nothing needs setting: `vercel.json` tells Vercel to run
   `node site/build.mjs` and publish `site/public`, and the build step reads the repository name
   from Vercel. The page offers the newest **published** release (drafts are not offered), picks
   the right file for each visitor's computer, and needs no redeploy for new releases.
   If the website lives in a different repository from the releases, set the environment
   variable `GLYPHBIND_REPO` = `owner/name` in the Vercel project.

   The site is plain HTML, CSS and JavaScript in `site/public` (no framework, no npm install):
   `index.html` (all sections), `style.css`, `app.js` (download links, screenshot viewer).
   Preview it locally with `GLYPHBIND_REPO=owner/name node site/build.mjs` and then
   `python -m http.server --directory site/public`. The screenshots in
   `site/public/assets/shots` are real captures of the app with made-up sample documents;
   retake them with a `--features demo` build (see `crates/glyphbind-app/src/demo.rs`).
5. **Later releases:** raise `version` in `Cargo.toml`, commit, tag `vX.Y.Z`, push the tag,
   publish the draft.

The download links have the form
`https://github.com/OWNER/REPO/releases/latest/download/<file>`, with these file names (the
release workflow gives every file a fixed name so the links never change):

| File | What |
|---|---|
| `Glyphbind-windows-x64-setup.exe`, `Glyphbind-windows-arm64-setup.exe` | Windows installers |
| `Glyphbind-windows-x64.zip`, `Glyphbind-windows-arm64.zip` | portable Windows copies |
| `Glyphbind-windows-x64.msix`, `Glyphbind-windows-arm64.msix`, `Glyphbind.msixbundle`, `Glyphbind.msixupload` | MSIX (sideloading, Microsoft Store) |
| `Glyphbind-macos-universal.dmg` | macOS, Apple Silicon and Intel |
| `Glyphbind-linux-x86_64.AppImage`, `Glyphbind-linux-aarch64.AppImage` | Linux, any distribution |
| `glyphbind-linux-amd64.deb`, `glyphbind-linux-arm64.deb` | Debian, Ubuntu |
| `Glyphbind-linux-x86_64.tar.gz`, `Glyphbind-linux-aarch64.tar.gz` | Linux, unpack and `./install.sh` |
| `Glyphbind-User-Manual.pdf`, `SHA256SUMS.txt` | the manual and checksums |

## What the release workflow builds

Everything is built by `.github/workflows/release.yml` when a tag such as `v0.1.0` is pushed
(or from the Actions tab). It makes a **draft** release with:

| Platform | Files | Made by |
|---|---|---|
| Windows x64 / ARM64 | installer, portable zip, MSIX | `packaging/windows/glyphbind.iss`, `packaging/msix/build-msix.ps1` |
| Microsoft Store | `.msixbundle`, `.msixupload` | release.yml (`msix-bundle` job) |
| macOS (Apple Silicon + Intel) | `.dmg` | `packaging/macos/build-macos.sh` |
| Linux x86_64 / aarch64 | `.AppImage`, `.deb`, `.tar.gz` | `packaging/linux/build-linux.sh` |
| Flathub | built from source | `packaging/linux/in.kishantiwari.glyphbind.yml` |
| Android 8+ (arm64, x86_64) | `.apk` | `crates/glyphbind-android` (cargo-apk) |

`SHA256SUMS.txt` lists every file's checksum. On this Windows machine, `package.ps1` still makes the
portable zip locally (GNU toolchain).

The version comes from `version` in the top-level `Cargo.toml`; change it there only.

## Microsoft Store (MSIX)

1. In Partner Center, reserve the name **Glyphbind** and open *Product identity*. It shows
   `Package/Identity/Name`, `Package/Identity/Publisher` (`CN=…`) and
   `Package/Properties/PublisherDisplayName`.
2. Add them as repository secrets `MSIX_IDENTITY_NAME`, `MSIX_PUBLISHER`,
   `MSIX_PUBLISHER_DISPLAY`. With them set, the MSIX files carry the Store identity and are
   left unsigned (the Store signs them).
3. Run the release, then upload `Glyphbind.msixupload` in the submission's *Packages* page.
4. The app declares `runFullTrust` (a desktop program) and `internetClient` (time-stamping,
   certificate checks, Crossref lookups; all optional). Give this reason for `runFullTrust`:
   "Desktop PDF editor built as a Win32 program; it reads and writes the user's documents and
   prints through the system."
5. Store requirements already met: no self-updater, per-user data in `%APPDATA%\Glyphbind`, file
   type association and `glyphbind://` links declared in the manifest. Inside the package the
   "Open with" menu item is hidden (the manifest does that job).

Before the first upload, check locally on a Windows machine with the Windows SDK:
`makeappx unpack` the .msix and run the *Windows App Certification Kit* on it.

## Windows code signing (optional)

Without a certificate the installer and .exe files work, but SmartScreen warns on first runs. With an
OV/EV code-signing certificate, add `WINDOWS_PFX_BASE64` (the .pfx, base64) and
`WINDOWS_PFX_PASSWORD`; the release then signs the programs, the installer and the sideload MSIX.

## macOS signing and notarisation (optional)

Without them the app is ad-hoc signed: users open it once, then choose **Open Anyway** under System Settings → Privacy & Security (macOS 14 or older: right-click → **Open**). With an Apple
Developer ID, add `MACOS_CERT_P12_BASE64`, `MACOS_CERT_PASSWORD`, `MACOS_SIGN_IDENTITY`
(`Developer ID Application: … (TEAMID)`), `APPLE_ID`, `APPLE_TEAM_ID` and `APPLE_APP_PASSWORD`
(an app-specific password). The .dmg is then signed, notarised and stapled.

## iPhone and iPad

The *ios* workflow builds the app on GitHub's Macs (Xcode 26), runs the tests on iOS and takes
pictures in a simulated iPhone and iPad (`packaging/ios/steps`). On a Mac of your own:
`packaging/ios/build.sh sim` or `packaging/ios/build.sh device`.

- `Glyphbind-ios-unsigned.ipa` does not install as it is: every iPhone and iPad app must be signed.
  TestFlight and the App Store need the Apple Developer Program (paid, yearly). With it, set
  `IOS_IDENTITY` (the certificate's name) and `IOS_PROFILE` (the .mobileprovision file) and run
  `build.sh device` again.
- Keep to Xcode 26 for now: the window library does not support what later SDKs ask for (scenes).

## Android

The `android` job builds `Glyphbind-android.apk` with cargo-apk on GitHub's Ubuntu machines
(Android SDK and NDK are preinstalled there; nothing Android is needed on this PC).

- **Signing key (important):** Android only installs an update over an app signed with the same
  key. Make one once and keep it safe (a password manager and a backup):

      keytool -genkeypair -keystore glyphbind.keystore -alias glyphbind -keyalg RSA -keysize 3072 -validity 10000

  then add the secrets `ANDROID_KEYSTORE_BASE64` (the file, base64) and
  `ANDROID_KEYSTORE_PASSWORD`. Without them the workflow signs with a throwaway key and warns.
- The app is the desktop interface on a touch screen: best on tablets. See the manual, 19.4, for
  what works differently (own file browser, saving to Documents/Glyphbind) and what is missing.
- Google Play would need an App Bundle (.aab), a target-SDK update each year and a policy
  review of the "all files access" permission; the APK is for direct download.

## Linux

The `.deb` recommends the helpers Glyphbind uses on Linux: `espeak-ng`
(read aloud), `cups-client` (printing), `xdg-utils` (e-mail, "Open with"), `wl-clipboard` or
`xclip` (copying pictures). apt installs them with it. Text recognition and spelling come with
Glyphbind: `packaging/tesseract/build.sh` makes the Tesseract that goes into every package, and
`packaging/ocr-check.sh` checks an installed Glyphbind.

For Flathub, generate the crate list first (Flatpak builds have no network):

    python3 flatpak-cargo-generator.py Cargo.lock -o packaging/linux/cargo-sources.json
    flatpak-builder --user --install --force-clean build packaging/linux/in.kishantiwari.glyphbind.yml

## winget

`winget/manifests/k/KishanTiwari/Glyphbind/<version>/` holds the three manifests (version,
installer, locale) in winget-pkgs' layout, pointing at the release's setup programs. For a new
release, copy the folder, change the version, URLs and SHA-256 (from the release's
SHA256SUMS.txt), run `winget validate --manifest <folder>`, and submit the folder to
https://github.com/microsoft/winget-pkgs as a pull request. Once merged:
`winget install KishanTiwari.Glyphbind`.

## Scoop (Windows)

`scoop/glyphbind.json` installs the portable zip. Put it in a repository `kishangeo/scoop-bucket`
(folder `bucket/`); then `scoop bucket add kishangeo https://github.com/kishangeo/scoop-bucket` and
`scoop install glyphbind`. For a new release, change `version`, the two addresses and `hash`.

## Films for the README and the website

`docs/media/*.txt` are the scripts of the three films. A build with `--features demo` plays one and
saves its frames; `film.py` makes the GIF, the MP4 and the still picture from them.

## Homebrew (macOS)

`homebrew/glyphbind.rb` is a cask. Put it in a tap repository
(`github.com/kishangeo/homebrew-tap`, file `Casks/glyphbind.rb`); then
`brew install --cask kishangeo/tap/glyphbind`. For a new release, change `version` and
`sha256` (of Glyphbind-macos-universal.dmg, from SHA256SUMS.txt).

## Icons

`python packaging/make_icons.py` remakes the MSIX tiles, the macOS `.icns` and the Linux icons
from `assets/logo/glyphbind-icon-512.png`.
