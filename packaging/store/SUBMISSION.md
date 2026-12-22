# Submitting Glyphbind to the Microsoft Store

Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

Everything the submission asks for is in this folder:

| What | Where |
|---|---|
| Listing text (description, features, search terms…) | `listing.md` (checked by `check_listing.py`) |
| Screenshots, 1376 x 899, in order | `screenshots/` |
| Store logos (300 x 300, 1080 x 1080 box art, 720 x 1080 poster) | `logos/` |
| Privacy policy | the website's `/privacy` page (`site/public/privacy.html`) |
| The package (`Glyphbind.msixupload`, x64 + ARM64) | made by the **store** workflow (step 3) |
| Certification notes, capability reasons, age-rating answers | below |

## 1. Partner Center account and the app's name

1. Sign up at https://partner.microsoft.com/dashboard/registration as an **individual** developer
   (Microsoft shows any registration fee during sign-up). Use your name as the publisher name:
   it appears in the Store as the developer.
2. Partner Center → **Apps and games** → **New product** → **MSIX or PWA app** → reserve the name
   **Glyphbind**. If it is taken, reserve another (for example "Glyphbind PDF") and change
   `<DisplayName>` in `packaging/msix/AppxManifest.xml` (two places) to match it exactly.

## 2. The package identity, as GitHub secrets

Partner Center → the app → **Product management** → **Product identity** shows three values.
Add each one in GitHub → kishangeo/glyphbind → **Settings** → **Secrets and variables** →
**Actions** → **New repository secret**:

| Secret | Partner Center value | Looks like |
|---|---|---|
| `MSIX_IDENTITY_NAME` | Package/Identity/Name | `12345KishanTiwari.Glyphbind` |
| `MSIX_PUBLISHER` | Package/Identity/Publisher | `CN=1A2B3C4D-…` |
| `MSIX_PUBLISHER_DISPLAY` | Package/Properties/PublisherDisplayName | `Kishan Tiwari` |

Copy them exactly: the Store rejects a package whose identity differs by one character.

## 3. Build the package

GitHub → **Actions** → **store** → **Run workflow** (branch `main`). After about 30 minutes the
run has an artifact **Glyphbind-msixupload**; download it and unzip it to get
`Glyphbind.msixupload`. (Do not unzip the .msixupload itself.)

If the run's Windows machine has the App Certification Kit, the artifact also holds
`wack-report.xml`; look for `OVERALL_RESULT="PASS"`. To run the kit yourself: install the
Windows SDK (it includes the "Windows App Certification Kit"), start it, choose
**Validate an app package**, and pick the `.msix` from the store-x64 artifact.

## 4. The submission

Partner Center → the app → **Start your submission**, then each page:

**Pricing and availability**
- Markets: all markets (or choose).
- Pricing: your choice (Free matches the website, which has no price).
- Visibility: Public.

**Properties**
- Category: **Productivity** (subcategory: none).
- Privacy policy URL: `https://glyphbind.vercel.app/privacy`.
- Website: `https://glyphbind.vercel.app/`. Support contact: `kishantiwari@iitkgp.ac.in`.
- "This product accesses, collects or transmits personal information": **No**.
- Product declarations: leave unticked except "This app has been tested to meet accessibility
  guidelines" only if you have tested it with a screen reader yourself (otherwise leave it).
- System requirements: Minimum memory 4 GB (recommended 8 GB); everything else default.

**Age ratings** (IARC questionnaire)
- Category: **Productivity / utility** (not a game, not a social or communication app).
- Violence, sexual content, language, controlled substances, gambling: **No** to all.
- Users can interact or share content with each other: **No**.
- Shares the user's location: **No**.
- Digital purchases: **No**.
- Unrestricted internet access (like a web browser): Glyphbind can save a web page the user
  enters as a PDF ("Web capture"), so the honest answer is **Yes**. Expect the rating to stay
  low with a note about internet access; answering No would misdescribe the app.

**Packages**
- Upload `Glyphbind.msixupload`. Device family: **Desktop** only (untick Xbox, Holographic, Team).

**Store listings → English (United States)**
- Paste the fields from `listing.md`; upload `screenshots/` (in order, with the captions) and the
  logos (`logos/`; the box art and poster are optional).

**Submission options → Notes for certification** (paste):

> Glyphbind is a desktop PDF editor (Win32, packaged as MSIX). No account or sign-in is needed.
> To test: open any PDF with Open (Ctrl+O) or the start screen; try Comment (highlight, note),
> Organize (page grid), Protect → Redact, and Ctrl+K (command palette). F1 opens the built-in
> user manual. Text recognition (OCR) is built in and works offline; the free Tesseract
> program, installed separately, is only used for scripts such as Russian or Hindi.
> The internetClient capability is used only when the user asks for: a DOI look-up (Crossref),
> a signature time stamp, a certificate revocation check, an OCR language download, or saving a
> web page as PDF. Offline mode (start screen) disables all network access.
> Process launches (reported by the optional "Blocked executables" test): PowerShell runs the
> built-in Windows voices for Read aloud (System.Speech); cmd starts the user's own text editor
> for LaTeX inverse search (Ctrl+click), with the command line the user sets; reg is only used
> by "Add to Open with", which is hidden in the Store package (the manifest declares PDF files
> instead). Nothing is launched without a user action.

**Restricted capability: runFullTrust** — when Partner Center asks why (paste):

> Glyphbind is a classic Win32 desktop application packaged with the Desktop Bridge. It needs
> full trust to read and write the PDF files the user opens and saves anywhere on their PC, to
> print through the Windows print dialog, to sign with certificates in the user's Windows
> certificate store and smart cards, and to run the user's own OCR engine (Tesseract) when they
> ask for text recognition. It has no services, drivers or background tasks.

Then **Submit to the Store**. Certification usually takes from a few hours to a few days;
Partner Center e-mails you the result, with the reason if anything must change.

## 5. Later versions

Raise `version` in `Cargo.toml` (the Store needs a higher version each time), commit, run the
**store** workflow again, and in Partner Center make a new submission with the new
`.msixupload` and "What's new" text.

## Good to know

- The Store signs the package; no code-signing certificate is needed for the Store.
- Inside the Store version, Help → "Add to Open with" is hidden: the package declares PDF files,
  `glyphbind://` links and the `glyphbind` command for the terminal itself.
- Settings live in the package's own copy of `%APPDATA%\Glyphbind`, separate from the zip or
  installer version.
