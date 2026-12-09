# Folio

A fast, simple PDF viewer and page editor for Windows.

## Features

- **Tabs:** open several PDFs at once (Ctrl+O, drag files onto the window, or pass them on the command line).
- **Recent files:** the last 10 files you opened are listed in the menu beside the open button and on the start screen. Files that no longer exist are marked as missing.
- **Viewer:** continuous scrolling, fit to width (Ctrl+0), fit a whole page (Ctrl+9), and zoom (Ctrl+Plus, Ctrl+Minus, Ctrl+mouse wheel).
- **Go to a page:** click "Page N of M" or press Ctrl+G, then type a page number.
- **Select and copy text:** drag across words, lines, and pages; double-click selects a word and triple-click a paragraph, and dragging after either grows by whole words or paragraphs. Shift+click extends the selection, Ctrl+A selects all, Escape clears it. A press on a page whose text is still being read starts the selection where you pressed once the text arrives. Ctrl+C copies paragraphs as flowing text, with wrapped lines joined and split words rejoined; right-click offers "Copy with original line breaks". Scanned pages have no text to select; the AI assistant can read them and copy their text.
- **Search:** Ctrl+F opens a search box over the page view. Matches are highlighted on the pages, Enter goes to the next match and Shift+Enter to the previous one, and the box shows the count ("3 of 41 matches", or "41 matches so far…" while pages are still being read, or "No matches"), with the next and previous buttons disabled when there is nothing to go to. Case is ignored; spaces and line breaks count as one space, so a phrase that wraps onto the next line is found, and a word split by a hyphen at the end of a line is joined. Escape closes the box and clears the highlights. Pages are read in the background, nearest first, so the window stays responsive on a long document, and the matches stay right when you delete, move or rotate pages.
- **Page thumbnails:** click to go to a page; Ctrl+click and Shift+click select several.
- **Organize pages:** drag thumbnails to reorder, rotate (Ctrl+R, Ctrl+Shift+R), delete (Delete), and copy selected pages to a new tab (Ctrl+N).
- **Insert a blank page** before (Ctrl+Shift+B) or after (Ctrl+B) the selected page, with the same size as that page. Undo removes it.
- **Copy pages between PDFs:** drag thumbnails onto another tab. Drop on the tab to add them at the end, or hold them over the tab until it opens and drop them at an exact position.
- **Undo and redo** (Ctrl+Z, Ctrl+Y) for every page change.
- **AI assistant** (the speech bubbles in the toolbar, or Ctrl+Shift+A): a panel on the right where you ask Claude for page changes in your own words, such as "delete the blank pages" or "move the appendix to the end". Claude reads the text of the pages, and looks at page images when a page has no text, such as a scan. It can delete, move, rotate and insert blank pages, go to a page, and copy text it read to the clipboard ("copy the text of page 3"). With "Ask first", each change, and each copy to the clipboard, shows as a card with Apply and Skip; with "Apply straight away", they happen at once. Every change is one undo step (Ctrl+Z), and none is saved until you save (Ctrl+S). If you change the pages while Claude works, Claude's next change is refused until it has looked at the page list again, so it never lands on the wrong page. Each tab has its own conversation, and its changes always go to that tab. Enter sends, Shift+Enter adds a line, Stop ends a running request at once, and New conversation starts over; a long conversation with many page images can get too large to send, and then a new one helps. Nothing is sent until you send a message; then Folio sends the page text and page images Claude asks for to Anthropic. The assistant uses Claude Opus 5.5 with the key from Settings, or the `ANTHROPIC_API_KEY` environment variable when Settings has none.
- **Settings** (the gear in the toolbar): put the tabs on top or on the right, and keep your Claude API key for the AI assistant. Paste the key once; Settings then shows only its last four characters, with a Remove button. The key is encrypted with Windows DPAPI for your user account and stored in `%LOCALAPPDATA%\Folio\api-key.bin`, never in the settings file.
- **Safe saving:** Ctrl+S saves, Ctrl+Shift+S saves as. Files are written to a temporary file first, so a failed save never damages the original. Folio asks before it closes a document with unsaved changes.

## Build

Requires Rust 1.95 or later (MSVC toolchain) on Windows 10 or 11.

```powershell
powershell -NoProfile -File scripts/get-pdfium.ps1
cargo build --release
```

Copy `deps\pdfium\bin\pdfium.dll` next to `target\release\folio.exe`. PDFium is licensed separately; its license is in `deps\pdfium\LICENSE`.

## Roadmap

1. View and organize pages (done).
2. An AI assistant that can carry out page changes on request (done). It reads page images, so it also works on scanned pages; Folio does no OCR of its own.
3. Highlights, notes, ink, form filling, and signatures.
4. Printing.

Not planned: exporting pages as images.

The [issues](https://github.com/zgriffiin/Folio/issues) track the work in each step.
