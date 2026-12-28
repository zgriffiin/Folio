<div align="center">

<img src="docs/icon.png" width="112" alt="Folio icon">

# Folio

**A fast, focused PDF viewer and page editor for Windows.**

Open a PDF, read it, find what you need, and put its pages in order.<br>
No account, no cloud, no ads, no waiting.

[![Download for Windows](https://img.shields.io/badge/Download-Folio%201.4-015bf4?style=for-the-badge&logo=windows&logoColor=white)](https://github.com/zgriffiin/Folio/releases/latest)

![Windows 10 and 11](https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4?logo=windows&logoColor=white)
![Written in Rust](https://img.shields.io/badge/Rust-1.95-b7410e?logo=rust&logoColor=white)
![Rendering by PDFium](https://img.shields.io/badge/rendering-PDFium-4285F4)
![MIT license](https://img.shields.io/badge/license-MIT-2e9d6a)

<img src="docs/screenshot.png" alt="Folio with two PDFs open in tabs, page thumbnails on the left, and a page with a highlight, a drawing and an open note on the right" width="900">

</div>

## Why Folio

Most PDF tools are either a web browser tab that can only look, or a large suite that wants an account before it shows a page. Folio sits in between: a small native app that opens in a moment and does the everyday page work well.

| | |
|---|---|
| ⚡ **Fast first** | Speed is the top rule. Start, open, scroll, zoom and search must never get slower, and every change to Folio is checked against that. |
| 🛡️ **Your file is safe** | A save never damages the original, every page change can be undone, and Folio asks before it closes unsaved work. |
| 🎯 **Direct** | Buttons and shortcuts do the work straight away. No chat assistant, no wizard, no subscriptions. |
| 🔒 **Private** | Folio connects to the internet only to check for updates, and only when you turn that on in Settings. It has no account and sends no telemetry. |
| ⌨️ **Keyboard-friendly** | Every common action has a shortcut, and every button has a clear label for screen readers. |

## Performance

Measured with the release build on an ordinary work laptop with integrated Intel graphics:

| | |
|---|---|
| Window on screen after launch | **about 0.4 s** |
| A 2,000-page, 16 MB PDF open in its tab | **under 0.8 s** |
| Memory with that 2,000-page PDF open | **about 160 MB** |
| Download size (installer) | **about 7 MB** |

How Folio stays fast:

- **The window never waits for PDFium.** All PDF work (opening, rendering, reading text, saving, printing) runs on one worker thread. The UI thread only draws, so scrolling stays smooth while pages are still rendering.
- **Only the pages you can see are rendered.** Each frame, the viewer replaces the list of pages it wants. Pages you scrolled past are dropped from the queue before they cost anything.
- **Visible pages come first.** Renders run in priority order: the pages in view, then the thumbnails, then the pages just above and below the view, so scrolling shows them at once.
- **No blank flashes when you zoom.** While a sharper render is on its way, the nearest size Folio already has stands in for it.
- **Memory stays bounded.** Page images are kept in a cache of about 160 MB that drops the least recently used pages first, and page text has its own size limit. A 2,000-page document does not need 2,000 pages of memory.
- **Search does not freeze the window.** Text is read in the background, nearest pages first, and matching takes at most 4 ms of each frame.
- **No disk access on the UI thread.** Opening files, checking recent files, and saving settings all happen in the background.
- **A lean build.** The release build is compiled with link-time optimization into one native executable plus `pdfium.dll`.

## Features

### Read

- **Tabs:** open several PDFs at once with Ctrl+O, by dragging files onto the window, or from the command line. Files you open from Windows Explorer open as tabs in the Folio window you used last, and that window comes to the front.
- **Recent files:** the last 10 files are on the start screen and in the menu beside the open button. Files that no longer exist are marked as missing.
- **Continuous scrolling** with fit to width, fit a whole page, and smooth zoom. Files open at fit page, so the whole first page shows; Settings can make them open at fit width instead.
- **Room for the page:** no bar runs along the foot of the window. In Settings, the toolbar can move from the top to a narrow strip on the left, and the tabs from the top to a list on the right; with both moved, the pages get the window's full height, and the page number and zoom are at the foot of the toolbar.
- **Nothing stays over the page:** a message that something went wrong shows in a bar above the pages and stays until you dismiss it. Only short notes, such as "Saved", appear over the foot of the pages, for a few seconds.
- **Go to a page:** click "Page N of M" or press Ctrl+G, then type a number.

### Find and copy

- **Search** (Ctrl+F) highlights every match on the pages and counts them ("3 of 41 matches"). Case is ignored, a phrase that wraps onto the next line is still found, and a word split by a hyphen at a line end is joined. The matches stay correct while you delete, move or rotate pages. A search keeps at most 10,000 matches; when a document has more, the count shows "10,000+ matches" and Enter and Shift+Enter go through the ones kept.
- **Select text** by dragging across words, lines and pages. Double-click selects a word, triple-click a paragraph, Shift+click extends the selection.
- **Clean copies:** Ctrl+C copies paragraphs as flowing text, with wrapped lines joined and split words rejoined. A copy across pages leaves out running headers, footers and page numbers, so a sentence that runs on to the next page stays whole. Sideways text, such as a stamp in the margin, stays in one piece. Right-click offers "Copy with original line breaks".
- Scanned pages have no text to select. Folio does no OCR.

### Organize pages

- **Thumbnails:** click to go to a page; Ctrl+click and Shift+click select several.
- **Reorder** by dragging thumbnails. **Rotate**, **delete**, and **insert a blank page** the same size as its neighbour.
- **Copy pages between PDFs:** drag thumbnails onto another tab. Drop on the tab to add them at the end, or hold them over the tab until it opens and drop them at an exact position.
- **New document from a selection:** Ctrl+N copies the selected pages to a new tab.
- **Undo and redo** every page change.

### Fill and sign

- **Fill in a form:** click a field to fill it in; Tab moves on to the next one. Undo takes a change back.
- **Fill & Sign** shows a bar with the tools for signing. It opens by itself for a PDF with a form.
- **Signers:** keep a signature and initials for each person who signs, drawn with the mouse or made from a picture. They stay on this PC.
- **Next place to sign** finds the signature fields, and the lines beside words such as "Signature" and "Initials". It shows your signature there. Drag it, resize it, then press Enter to place it. Escape drops it. Or click "Sign" or "Initials" to put one anywhere.
- A drawn signature stays sharp at any zoom and in print. A save keeps the form fillable.
- It is not a certificate-based digital signature.

### Mark up

- **Highlight text:** select it, then right-click and choose **Highlight**. Or open the **Mark up** bar, choose **Highlight** and drag over the text.
- **Notes:** choose **Note**, click the place on the page, and type the note.
- **Drawings:** choose **Draw** and draw on the page. Lines you draw on a page one after another make one drawing.
- Click a highlight, a note or a drawing to read its comment, change it, or delete it. This also works for the ones made in other PDF programs.
- Highlights, notes and drawings are saved as standard PDF comments, so other PDF programs show them too. They print with the page, and Undo takes each one back.

### Save safely

- Ctrl+S saves and Ctrl+Shift+S saves as. Folio writes a new temporary file first and then swaps it into place, so a failed save never damages the original. The file keeps its permissions and its "downloaded from the internet" mark.

### Print

- **Printing** (Ctrl+P) opens the Windows print dialog: all pages, the pages selected in the thumbnails, or a range such as `1-3, 7`, with your printer, copies and printer settings.
- Folio prints what the tab shows now, edits not saved yet included. Each page is fitted to the paper and centered, on portrait or landscape paper to match its shape.
- PDFium draws the pages straight onto the printer, so text and lines stay sharp. The window stays usable while it prints, and a bar above the pages shows the progress and a Cancel button.

## Keyboard shortcuts

| Action | Shortcut |
|---|---|
| Open a PDF | Ctrl+O |
| Save / Save as | Ctrl+S / Ctrl+Shift+S |
| Print | Ctrl+P |
| Close the tab | Ctrl+W |
| Next / previous tab | Ctrl+Tab / Ctrl+Shift+Tab |
| Search | Ctrl+F (Enter for next, Shift+Enter for previous) |
| Go to a page | Ctrl+G |
| Zoom in / out | Ctrl+Plus / Ctrl+Minus, or Ctrl+mouse wheel |
| Fit width / fit page | Ctrl+0 / Ctrl+9 |
| Select all text / copy | Ctrl+A / Ctrl+C |
| Rotate right / left | Ctrl+R / Ctrl+Shift+R |
| Delete the selected pages | Delete |
| Blank page after / before | Ctrl+B / Ctrl+Shift+B |
| Copy selected pages to a new tab | Ctrl+N |
| Undo / redo | Ctrl+Z / Ctrl+Y or Ctrl+Shift+Z |
| Next / previous form field | Tab / Shift+Tab |
| Place the signature, or drop it | Enter / Escape |
| Put away the Highlight, Note or Draw tool | Escape |
| Clear the selection, close search | Escape |

## Install

1. Download **`Folio-setup-1.4.0.exe`** from the [latest release](https://github.com/zgriffiin/Folio/releases/latest).
2. Run it and choose to install for all users (needs admin rights) or for your Windows account only (no admin rights).
3. On the last page, choose to open Windows Settings and click **Set default** to make Folio your PDF viewer. Windows does not let an app make itself the default.

The installer is not code-signed yet, so Windows SmartScreen may say "Windows protected your PC". Click **More info**, then **Run anyway**. To remove Folio, use Settings > Apps > Installed apps.

Prefer no installer? Download the `.zip` from the same release, extract it, and run `folio.exe`. Keep `pdfium.dll` in the same folder.

### Updates

To update Folio, run a newer setup. Or let Folio tell you about new versions: in Folio's Settings, turn on **Check for updates when Folio starts**. It is off until you turn it on. When it is on, Folio asks GitHub for the latest release each time it starts, in the background, and shows a notice when a newer version exists. **Update now** downloads the new setup, checks it against the release's `SHA256SUMS.txt`, whose signature (`SHA256SUMS.txt.minisig`) Folio first checks with the publisher's public key built into it (a release without that signature gets a link to its page, like a `.zip` copy), asks about unsaved changes, then closes Folio and installs the update the same way (for all users or for your account), and starts Folio again. If other Folio windows are open, Folio asks you to close them first, because the setup would close them. You can cancel a download that is running. A copy from the `.zip` gets a link to the release page instead. If the check fails, Folio says nothing.

## Build from source

Requires Rust 1.95 or later (MSVC toolchain) on Windows 10 or 11.

```powershell
powershell -NoProfile -File scripts/get-pdfium.ps1   # fetches the pinned, checksum-verified pdfium.dll
cargo build --release
```

Copy `deps\pdfium\bin\pdfium.dll` next to `target\release\folio.exe`. PDFium and the libraries inside it are licensed separately; their licenses are in `deps\pdfium\licenses`. `powershell -NoProfile -File scripts/third-party-licenses.ps1` writes them, with those of the Rust crates and fonts in `folio.exe`, to `target\THIRD-PARTY-LICENSES.txt`, which goes with every copy of Folio.

To build the setup wizard, install Inno Setup 6 (`winget install --id JRSoftware.InnoSetup --scope user`) and run `powershell -NoProfile -File scripts/build-installer.ps1`. It writes `target\installer\Folio-setup-<version>.exe`, and signs the list of checksums next to it, so it also needs minisign (`winget install jedisct1.minisign`) and the publisher's release key, which asks for its password. Its public half is `installer\release-key.pub`; the secret key stays out of the repository, at `$env:USERPROFILE\.minisign\folio-release.key` or wherever `$env:FOLIO_RELEASE_KEY` points. Attach `SHA256SUMS.txt` and `SHA256SUMS.txt.minisig` to the release together with the setup.

### Quality gate

`powershell -NoProfile -File scripts/check.ps1` runs what CI runs on every change and every week: checks for vulnerable or outdated dependencies, formatting, Clippy with warnings as errors, size and complexity limits, and the full test suite. The tests include page-model unit tests, 2,000 random edit, undo and redo sequences, engine tests against the real PDFium, and end-to-end UI tests that drive the app through its accessible labels.

## Roadmap

1. ✅ View, organize and print pages (this version).
2. ✅ Form filling and signatures, highlights, notes and drawings.

Not planned: exporting pages as images, an AI assistant, and OCR.

The [issues](https://github.com/zgriffiin/Folio/issues) track the work in each step.

## License

Folio is released under the [MIT license](LICENSE). It renders PDFs with [PDFium](https://pdfium.googlesource.com/pdfium/). PDFium, the libraries inside it, and the Rust crates and fonts in `folio.exe` have their own licenses, which come with the setup and the `.zip` in `THIRD-PARTY-LICENSES.txt`.
